//! Gateway HTTP listener via `product-os-server`; upstream via `product-os-request`.

use std::path::Path;
use std::sync::Arc;

use crate::config::file::{discover_config, from_file};
use crate::config::{GatewayConfig, SandboxConfig};
use crate::events;
use crate::logging;
use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt};
use http::Method as HttpMethod;
use http::header::CONTENT_TYPE;
use http_body_util::{BodyDataStream, BodyExt};
use product_os_http_body::BodyBytes;
use product_os_log_trace::LogTrace;
use product_os_request::{
    Method as PosMethod, ProductOSClient, ProductOSRequestClient, ProductOSRequester,
    ProductOSResponse,
};
use product_os_server::shared::{Body, Request, Response, ResponseBuilder, State, StatusCode};
use product_os_server::{ProductOSServer, ServerConfig};
use serde_json::Value;
use tokio_stream::wrappers::UnboundedReceiverStream;

use super::filter::{
    CompiledPatterns, apply_input_filters, apply_output_filters, compiled_from_config,
    sse_data_line_violates,
};

/// CLI-facing options merged with `[gateway]` from config.
pub struct ServeCli {
    pub config_path: Option<std::path::PathBuf>,
    pub listen: Option<String>,
    pub upstream: Option<String>,
    pub path_prefix: Option<String>,
}

pub struct ServeOptions {
    pub listen: String,
    pub upstream: String,
    pub path_prefix: String,
    pub auth_token: Option<String>,
    pub gateway: GatewayConfig,
    pub max_body: usize,
    pub input_pats: CompiledPatterns,
    pub output_pats: CompiledPatterns,
}

pub struct ProxyState {
    pub client: ProductOSRequestClient,
    pub upstream: String,
    pub path_prefix: String,
    pub auth_token: Option<String>,
    pub gateway: GatewayConfig,
    pub input_pats: CompiledPatterns,
    pub output_pats: CompiledPatterns,
    pub max_body: usize,
    pub log_trace: LogTrace,
}

fn load_sandbox(path: &Option<std::path::PathBuf>) -> Result<SandboxConfig, String> {
    if let Some(p) = path {
        from_file(p).map_err(|e| e.to_string())
    } else if let Some(p) = discover_config() {
        from_file(&p).map_err(|e| e.to_string())
    } else {
        Ok(SandboxConfig::default())
    }
}

/// Resolve listen address, upstream URL, path prefix, and compiled filters.
pub fn merge_serve_options(cli: ServeCli) -> Result<ServeOptions, String> {
    let file = load_sandbox(&cli.config_path)?;
    let gw = file.gateway.unwrap_or_default();
    let listen = cli
        .listen
        .or(gw.listen.clone())
        .unwrap_or_else(|| "127.0.0.1:8742".to_string());
    let upstream = cli.upstream.or(gw.upstream.clone()).ok_or_else(|| {
        "upstream URL required: use --upstream or set [gateway].upstream in config".to_string()
    })?;
    let path_prefix = cli
        .path_prefix
        .or(gw.path_prefix.clone())
        .unwrap_or_else(|| "/v1".to_string());
    gw.validate().map_err(|e| e.to_string())?;
    let auth_token = match gw.auth_token_env.as_deref() {
        Some(name) => {
            let token = std::env::var(name)
                .map_err(|_| format!("gateway.auth_token_env '{name}' is not set"))?;
            if token.is_empty() {
                return Err("gateway auth token must not be empty".into());
            }
            Some(token)
        }
        None => None,
    };
    let addr: std::net::SocketAddr = listen
        .parse()
        .map_err(|_| format!("invalid listen address '{listen}' (expected host:port)"))?;
    if !addr.ip().is_loopback() && auth_token.is_none() {
        return Err(
            "gateway must configure auth_token_env before binding a non-loopback address".into(),
        );
    }
    let max_body = gw.max_request_body_bytes.unwrap_or(10 * 1024 * 1024) as usize;
    let input_pats = compiled_from_config(&gw)?;
    let output_pats = compiled_from_config(&gw)?;
    Ok(ServeOptions {
        listen,
        upstream,
        path_prefix,
        auth_token,
        gateway: gw,
        max_body,
        input_pats,
        output_pats,
    })
}

fn parse_listen(s: &str) -> Result<(String, u16), String> {
    s.parse::<std::net::SocketAddr>()
        .map(|a| (a.ip().to_string(), a.port()))
        .map_err(|_| format!("invalid listen address '{s}' (expected host:port)"))
}

/// Run the gateway until the process is interrupted. Uses [`ProductOSServer::create_http_server`]
/// so all inbound HTTP is handled by **product-os-server**.
pub async fn run_serve(opts: ServeOptions) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let (log_trace, counters) = logging::model_sandbox_log_trace().with_statistics();
    let _dispatch_monitor = product_os_log_trace::tracing::DispatchMonitor::start(
        "product_os_model_sandbox_gateway",
        counters,
        std::time::Duration::from_secs(60),
    );
    logging::emit(&log_trace, &events::GATEWAY_STARTED);
    let mut requester = ProductOSRequester::new();
    requester.set_log_trace(log_trace.clone());
    requester.set_timeout(600_000);
    requester.set_connect_timeout(30_000);
    let mut client = ProductOSRequestClient::new();
    client.build(&requester);

    let state = Arc::new(ProxyState {
        client,
        upstream: opts.upstream.trim_end_matches('/').to_string(),
        path_prefix: opts.path_prefix,
        auth_token: opts.auth_token,
        gateway: opts.gateway,
        input_pats: opts.input_pats,
        output_pats: opts.output_pats,
        max_body: opts.max_body,
        log_trace: log_trace.clone(),
    });

    let (host, port) = parse_listen(&opts.listen)?;
    let mut config = ServerConfig::new();
    config.network.host = host;
    config.network.port = port;
    config.network.protocol = "http".to_string();
    config.network.secure = false;
    config.network.listen_all_interfaces =
        opts.listen.contains("0.0.0.0") || opts.listen.contains("::");

    let listen_all = config.network.listen_all_interfaces;
    let mut server =
        ProductOSServer::new_with_state_with_config_and_log_trace(config, state, log_trace);
    server.set_fallback_handler(proxy_handler);

    server
        .create_http_server(true, listen_all, None, None, false)
        .await?;

    Ok(())
}

/// Validate `[gateway]` in a config file (regex patterns, model lists).
pub fn run_gateway_check(config_path: &Path) -> Result<(), String> {
    let cfg = from_file(config_path).map_err(|e| e.to_string())?;
    let gw = cfg
        .gateway
        .ok_or_else(|| "config has no [gateway] section".to_string())?;
    gw.validate().map_err(|e| e.to_string())?;
    compiled_from_config(&gw)?;
    Ok(())
}

fn json_error(status: StatusCode, msg: &str) -> Response {
    let body = serde_json::json!({ "error": msg });
    ResponseBuilder::new()
        .status(status)
        .header("content-type", "application/json")
        .body(Body::from(body.to_string()))
        .unwrap_or_else(|_| Response::new(Body::from(r#"{"error":"internal"}"#)))
}

fn forward_request_header(name: &str) -> bool {
    !matches!(
        name.to_ascii_lowercase().as_str(),
        "host"
            | "connection"
            | "keep-alive"
            | "proxy-authenticate"
            | "proxy-authorization"
            | "te"
            | "trailers"
            | "transfer-encoding"
            | "upgrade"
            | "content-length"
    )
}

fn skip_response_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "connection" | "keep-alive" | "transfer-encoding" | "upgrade" | "trailer"
    )
}

fn build_upstream_url(base: &str, path_and_query: &str) -> Result<String, String> {
    let base = base.trim_end_matches('/');
    let url = format!("{base}{path_and_query}");
    http::Uri::try_from(url.as_str()).map_err(|e| format!("invalid upstream URL: {e}"))?;
    Ok(url)
}

fn path_under_prefix(path: &str, prefix: &str) -> bool {
    let p = prefix.trim_end_matches('/');
    path == p || path.starts_with(&format!("{p}/"))
}

fn should_scan_request(path: &str, method: &HttpMethod, headers: &http::HeaderMap) -> bool {
    if *method != HttpMethod::POST {
        return false;
    }
    if !(path.contains("chat/completions") || path.ends_with("/completions")) {
        return false;
    }
    headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_ascii_lowercase().contains("json"))
        .unwrap_or(false)
}

fn pos_upstream_parts(
    pos: &ProductOSResponse<BodyBytes>,
) -> Result<(http::StatusCode, http::HeaderMap), String> {
    let code = pos.status_code();
    if code == 0 {
        return Err("no upstream response".to_string());
    }
    let status =
        http::StatusCode::from_u16(code).map_err(|_| "invalid upstream status".to_string())?;
    let map = pos
        .try_get_headers()
        .ok_or_else(|| "no upstream response".to_string())?;
    let mut headers = http::HeaderMap::new();
    for (k, v) in map {
        if let (Ok(name), Ok(value)) = (
            http::HeaderName::from_bytes(k.as_bytes()),
            http::HeaderValue::from_str(&v),
        ) {
            headers.insert(name, value);
        }
    }
    Ok((status, headers))
}

fn build_from_upstream(
    status: http::StatusCode,
    upstream_headers: &http::HeaderMap,
    body: Body,
) -> Result<Response, String> {
    let sc =
        StatusCode::from_u16(status.as_u16()).map_err(|_| "invalid upstream status".to_string())?;
    let mut builder = ResponseBuilder::new().status(sc);
    for (k, v) in upstream_headers.iter() {
        if skip_response_header(k.as_str()) {
            continue;
        }
        builder = builder.header(k, v);
    }
    builder.body(body).map_err(|e| e.to_string())
}

fn pos_method(m: &HttpMethod) -> PosMethod {
    match *m {
        HttpMethod::GET => PosMethod::GET,
        HttpMethod::POST => PosMethod::POST,
        HttpMethod::PUT => PosMethod::PUT,
        HttpMethod::PATCH => PosMethod::PATCH,
        HttpMethod::DELETE => PosMethod::DELETE,
        HttpMethod::HEAD => PosMethod::HEAD,
        HttpMethod::OPTIONS => PosMethod::OPTIONS,
        HttpMethod::TRACE => PosMethod::TRACE,
        HttpMethod::CONNECT => PosMethod::CONNECT,
        _ => PosMethod::ANY,
    }
}

async fn proxy_handler(State(state): State<Arc<ProxyState>>, req: Request) -> Response {
    let mut stage = "proxy_response";
    match proxy_inner(state.clone(), req, &mut stage).await {
        Ok(r) => r,
        Err(_error) => {
            logging::emit_proxy_failure(&state.log_trace, stage);
            json_error(StatusCode::INTERNAL_SERVER_ERROR, "upstream request failed")
        }
    }
}

async fn proxy_inner(
    state: Arc<ProxyState>,
    req: Request,
    stage: &mut &'static str,
) -> Result<Response, String> {
    let method = req.method().clone();
    let uri = req.uri().clone();
    let headers = req.headers().clone();
    let path = uri.path().to_string();

    if let Some(expected) = state.auth_token.as_deref()
        && !request_has_bearer_token(&headers, expected)
    {
        *stage = "authentication_response";
        return ResponseBuilder::new()
            .status(StatusCode::UNAUTHORIZED)
            .header("www-authenticate", "Bearer")
            .body(Body::from("gateway authentication required"))
            .map_err(|e| e.to_string());
    }

    if !path_under_prefix(&path, &state.path_prefix) {
        *stage = "path_response";
        return ResponseBuilder::new()
            .status(StatusCode::NOT_FOUND)
            .body(Body::from("path not allowed for this gateway"))
            .map_err(|e| e.to_string());
    }

    let pq = uri
        .path_and_query()
        .map(|pq| pq.as_str().to_string())
        .unwrap_or_else(|| path.clone());
    *stage = "upstream_url";
    let url = build_upstream_url(&state.upstream, &pq)?;

    *stage = "request_body";
    let collected = req.into_body().collect().await.map_err(|e| e.to_string())?;
    let mut body_bytes = collected.to_bytes();

    if body_bytes.len() > state.max_body {
        return Ok(json_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "request body exceeds max_request_body_bytes",
        ));
    }

    if should_scan_request(&path, &method, &headers)
        && !body_bytes.is_empty()
        && let Ok(mut v) = serde_json::from_slice::<Value>(&body_bytes)
    {
        match apply_input_filters(&mut v, &state.gateway, &state.input_pats) {
            Ok(()) => {
                *stage = "input_encoding";
                body_bytes = Bytes::from(serde_json::to_vec(&v).map_err(|e| e.to_string())?);
            }
            Err(e) => return Ok(json_error(StatusCode::BAD_REQUEST, &e)),
        }
    }

    let mut pos_req = state.client.new_request(pos_method(&method), &url);
    for (k, v) in headers.iter() {
        if forward_request_header(k.as_str())
            && let Ok(sv) = v.to_str()
        {
            pos_req.add_header(k.as_str(), sv, false);
        }
    }
    pos_req.body = Some(BodyBytes::new(body_bytes));

    *stage = "upstream_request";
    let pos_resp = state
        .client
        .request_stream(pos_req)
        .await
        .map_err(|e| e.to_string())?;
    *stage = "upstream_response";
    let (status, resp_headers) = pos_upstream_parts(&pos_resp)?;
    let ctype = resp_headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    if ctype.contains("text/event-stream") {
        if state.output_pats.is_empty() {
            let body = pos_resp
                .into_body()
                .ok_or_else(|| "no upstream body".to_string())?;
            let stream =
                BodyDataStream::new(body).map_err(|e| std::io::Error::other(e.to_string()));
            return build_from_upstream(
                status,
                &resp_headers,
                Body::from_stream(observe_response_stream(stream, state.log_trace.clone())),
            );
        }
        return stream_sse_filtered(pos_resp, state.output_pats.clone(), state.log_trace.clone())
            .await;
    }

    if ctype.contains("application/json") {
        *stage = "upstream_body";
        let bytes = state
            .client
            .bytes(pos_resp)
            .await
            .map_err(|e| e.to_string())?;
        if let Ok(mut v) = serde_json::from_slice::<Value>(&bytes) {
            if apply_output_filters(&mut v, &state.gateway, &state.output_pats).is_err() {
                return Ok(json_error(
                    StatusCode::BAD_GATEWAY,
                    "response blocked by gateway output policy",
                ));
            }
            *stage = "output_encoding";
            let out = serde_json::to_vec(&v).map_err(|e| e.to_string())?;
            *stage = "response_build";
            return build_from_upstream(status, &resp_headers, Body::from(out));
        }
        *stage = "response_build";
        return build_from_upstream(status, &resp_headers, Body::from(bytes));
    }

    let body = pos_resp
        .into_body()
        .ok_or_else(|| "no upstream body".to_string())?;
    let stream = BodyDataStream::new(body).map_err(|e| std::io::Error::other(e.to_string()));
    build_from_upstream(
        status,
        &resp_headers,
        Body::from_stream(observe_response_stream(stream, state.log_trace.clone())),
    )
}

fn request_has_bearer_token(headers: &http::HeaderMap, expected: &str) -> bool {
    let Some(value) = headers.get("authorization").and_then(|v| v.to_str().ok()) else {
        return false;
    };
    let Some(token) = value.strip_prefix("Bearer ") else {
        return false;
    };
    constant_time_eq(token.as_bytes(), expected.as_bytes())
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    let mut difference = left.len() ^ right.len();
    let max = left.len().max(right.len());
    for index in 0..max {
        difference |= usize::from(*left.get(index).unwrap_or(&0) ^ *right.get(index).unwrap_or(&0));
    }
    difference == 0
}

#[derive(Debug)]
struct OutputPolicyBlocked;

impl std::fmt::Display for OutputPolicyBlocked {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SSE line blocked by gateway policy")
    }
}

impl std::error::Error for OutputPolicyBlocked {}

struct ResponseStreamObservation {
    trace: Option<LogTrace>,
    chunks: u64,
    bytes: u64,
}

impl ResponseStreamObservation {
    fn finish(
        &mut self,
        descriptor: &'static product_os_log_trace::EventDescriptor,
        reason: &'static str,
        outcome: &'static str,
        explanation: &'static str,
    ) {
        if let Some(trace) = self.trace.take() {
            logging::emit_gateway_stream_end(
                &trace,
                descriptor,
                reason,
                outcome,
                explanation,
                self.chunks,
                self.bytes,
            );
        }
    }
}

impl Drop for ResponseStreamObservation {
    fn drop(&mut self) {
        // A hook must not replace an existing panic during body cleanup.
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.finish(
                &events::GATEWAY_STREAM_INTERRUPTED,
                "body_dropped",
                "interrupted",
                "The HTTP response body was dropped before end of stream. Counts cover chunks yielded locally; peer receipt is unconfirmed.",
            );
        }));
    }
}

fn observe_response_stream<S>(
    stream: S,
    trace: LogTrace,
) -> impl futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static
where
    S: futures_util::Stream<Item = Result<Bytes, std::io::Error>> + Send + 'static,
{
    let observation = ResponseStreamObservation {
        trace: Some(trace),
        chunks: 0,
        bytes: 0,
    };
    futures_util::stream::unfold(
        (Box::pin(stream), observation),
        |(mut stream, mut observation)| async move {
            if observation.trace.is_none() {
                return None;
            }
            match stream.next().await {
                Some(Ok(chunk)) => {
                    observation.chunks = observation.chunks.saturating_add(1);
                    observation.bytes = observation.bytes.saturating_add(chunk.len() as u64);
                    Some((Ok(chunk), (stream, observation)))
                }
                Some(Err(error)) => {
                    let blocked = error
                        .get_ref()
                        .is_some_and(|source| source.is::<OutputPolicyBlocked>());
                    if blocked {
                        observation.finish(
                        &events::GATEWAY_STREAM_FAILED,
                        "output_policy_blocked",
                        "failed",
                        "The gateway output policy blocked a stream line. Counts cover chunks yielded before rejection; content and peer receipt are excluded.",
                    );
                    } else {
                        observation.finish(
                        &events::GATEWAY_STREAM_FAILED,
                        "upstream_stream_error",
                        "failed",
                        "Reading the upstream response stream failed. Counts cover chunks yielded locally; error payloads and peer receipt are excluded.",
                    );
                    }
                    Some((Err(error), (stream, observation)))
                }
                None => {
                    observation.finish(
                    &events::GATEWAY_STREAM_COMPLETED,
                    "end_of_stream",
                    "completed",
                    "The gateway response body reached end of stream. Counts cover chunks yielded locally; peer receipt is unconfirmed.",
                );
                    None
                }
            }
        },
    )
}

async fn stream_sse_filtered(
    pos_resp: ProductOSResponse<BodyBytes>,
    pats: CompiledPatterns,
    trace: LogTrace,
) -> Result<Response, String> {
    let (status, resp_headers) = pos_upstream_parts(&pos_resp)?;

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Bytes, std::io::Error>>();

    tokio::spawn(async move {
        let Some(body) = pos_resp.into_body() else {
            let _ = tx.send(Err(std::io::Error::other("no upstream body")));
            return;
        };
        let mut stream =
            BodyDataStream::new(body).map_err(|e| std::io::Error::other(e.to_string()));
        let mut line_buf: Vec<u8> = Vec::new();
        loop {
            let item = tokio::select! {
                biased;
                _ = tx.closed() => return,
                item = stream.next() => match item {
                    Some(item) => item,
                    None => break,
                },
            };
            match item {
                Ok(chunk) => {
                    for &b in chunk.iter() {
                        line_buf.push(b);
                        if b == b'\n' {
                            let line = String::from_utf8_lossy(&line_buf);
                            if sse_data_line_violates(&line, &pats) {
                                let _ = tx.send(Err(std::io::Error::other(OutputPolicyBlocked)));
                                return;
                            }
                            if tx.send(Ok(Bytes::copy_from_slice(&line_buf))).is_err() {
                                return;
                            }
                            line_buf.clear();
                        }
                    }
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                    return;
                }
            }
        }
        if !line_buf.is_empty() {
            let line = String::from_utf8_lossy(&line_buf);
            if sse_data_line_violates(&line, &pats) {
                let _ = tx.send(Err(std::io::Error::other(OutputPolicyBlocked)));
                return;
            }
            let _ = tx.send(Ok(Bytes::copy_from_slice(&line_buf)));
        }
    });

    let s = UnboundedReceiverStream::new(rx);
    build_from_upstream(
        status,
        &resp_headers,
        Body::from_stream(observe_response_stream(s, trace)),
    )
}

#[cfg(test)]
mod auth_tests {
    use super::*;

    #[test]
    fn bearer_token_check_accepts_only_exact_token() {
        let mut headers = http::HeaderMap::new();
        headers.insert("authorization", "Bearer correct-token".parse().unwrap());
        assert!(request_has_bearer_token(&headers, "correct-token"));
        assert!(!request_has_bearer_token(&headers, "wrong-token"));
        assert!(!request_has_bearer_token(&headers, "correct-token-extra"));
    }

    #[test]
    fn constant_time_comparison_handles_different_lengths() {
        assert!(constant_time_eq(b"same", b"same"));
        assert!(!constant_time_eq(b"same", b"sam"));
        assert!(!constant_time_eq(b"same", b"sane"));
    }
}

#[cfg(test)]
mod stream_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
    use std::sync::Mutex;

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<(String, Vec<(String, String)>)>>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .filter_map(|field| {
                    let value = match field.value {
                        FieldValue::Code(value) => value.to_string(),
                        FieldValue::Explanation(value) => value.as_str().to_string(),
                        FieldValue::Count(value) => value.to_string(),
                        _ => return None,
                    };
                    Some((field.key.to_string(), value))
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().to_string(), fields));
            Ok(())
        }
    }

    fn assert_event(capture: &Capture, code: &str, reason: &str, chunks: &str, bytes: &str) {
        let events = capture.0.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, code);
        let fields = &events[0].1;
        for (key, value) in [("reason", reason), ("chunks", chunks), ("bytes", bytes)] {
            assert!(fields.iter().any(|(k, v)| k == key && v == value));
        }
        assert!(!format!("{fields:?}").contains("PRIVATE"));
    }

    #[tokio::test]
    async fn stream_completion_and_drop_report_locally_yielded_counts() {
        for complete in [false, true] {
            let capture = Capture::default();
            let input = futures_util::stream::iter([
                Ok(Bytes::from_static(b"PRIVATE")),
                Ok(Bytes::from_static(b"more")),
            ]);
            let mut stream = Box::pin(observe_response_stream(
                input,
                LogTrace::new(capture.clone()),
            ));
            assert_eq!(stream.next().await.unwrap().unwrap(), "PRIVATE");
            if complete {
                assert_eq!(stream.next().await.unwrap().unwrap(), "more");
                assert!(stream.next().await.is_none());
            }
            drop(stream);
            if complete {
                assert_event(
                    &capture,
                    "product_os.model_sandbox.gateway.stream.completed",
                    "end_of_stream",
                    "2",
                    "11",
                );
            } else {
                assert_event(
                    &capture,
                    "product_os.model_sandbox.gateway.stream.interrupted",
                    "body_dropped",
                    "1",
                    "7",
                );
            }
        }
    }

    #[tokio::test]
    async fn stream_errors_distinguish_policy_from_upstream_without_payloads() {
        for blocked in [false, true] {
            let capture = Capture::default();
            let error = if blocked {
                std::io::Error::other(OutputPolicyBlocked)
            } else {
                std::io::Error::other("PRIVATE upstream detail")
            };
            let input = futures_util::stream::iter([Ok(Bytes::from_static(b"abc")), Err(error)]);
            let mut stream = Box::pin(observe_response_stream(
                input,
                LogTrace::new(capture.clone()),
            ));
            assert!(stream.next().await.unwrap().is_ok());
            assert!(stream.next().await.unwrap().is_err());
            assert!(stream.next().await.is_none());
            drop(stream);
            assert_event(
                &capture,
                "product_os.model_sandbox.gateway.stream.failed",
                if blocked {
                    "output_policy_blocked"
                } else {
                    "upstream_stream_error"
                },
                "1",
                "3",
            );
        }
    }

    #[tokio::test]
    async fn filtered_sse_reports_block_after_prior_output() {
        const FIRST: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"safe\"}}]}\n";
        const BLOCKED: &str =
            "data: {\"choices\":[{\"delta\":{\"content\":\"PRIVATE_BLOCKED\"}}]}\n";
        let capture = Capture::default();
        let body = BodyBytes::new(Bytes::from(format!("{FIRST}{BLOCKED}")));
        let upstream = ProductOSResponse::from_response(http::Response::new(body), String::new());
        let patterns = CompiledPatterns::compile(&["PRIVATE_BLOCKED".into()]).unwrap();
        let response = stream_sse_filtered(upstream, patterns, LogTrace::new(capture.clone()))
            .await
            .unwrap();
        let mut body = response.into_body();
        let first = body.frame().await.unwrap().unwrap().into_data().unwrap();
        assert_eq!(first, FIRST);
        assert!(body.frame().await.unwrap().is_err());
        drop(body);
        assert_event(
            &capture,
            "product_os.model_sandbox.gateway.stream.failed",
            "output_policy_blocked",
            "1",
            &FIRST.len().to_string(),
        );
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use crate::logging::tests::Capture;
    use product_os_server::shared::RequestBuilder;

    fn state(upstream: &str, capture: Arc<Capture>) -> Arc<ProxyState> {
        Arc::new(ProxyState {
            client: ProductOSRequestClient::new(),
            upstream: upstream.into(),
            path_prefix: "/".into(),
            auth_token: None,
            gateway: GatewayConfig::default(),
            input_pats: CompiledPatterns::compile(&[]).unwrap(),
            output_pats: CompiledPatterns::compile(&[]).unwrap(),
            max_body: 1024,
            log_trace: LogTrace::from_arc(capture),
        })
    }

    #[tokio::test]
    async fn diagnostic_sandbox_proxy_actual_url_and_body_failures() {
        let capture = Arc::new(Capture::default());
        let response = proxy_handler(
            State(state("PRIVATE invalid URL", capture.clone())),
            RequestBuilder::new()
                .uri("/PRIVATE_query")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(capture.0.lock().unwrap().last().unwrap().2, "upstream_url");
        let broken = futures_util::stream::once(async {
            Err::<Bytes, _>(std::io::Error::other("PRIVATE body error"))
        });
        let response = proxy_handler(
            State(state("https://example.invalid", capture.clone())),
            RequestBuilder::new()
                .uri("/")
                .body(Body::from_stream(broken))
                .unwrap(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(capture.0.lock().unwrap().last().unwrap().2, "request_body");
    }
}
