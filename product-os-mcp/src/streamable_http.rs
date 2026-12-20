//! MCP Streamable HTTP client supporting the stateless 2026 protocol and the
//! handshake-based Streamable HTTP revisions introduced in 2025.
#![allow(missing_docs)]

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use futures::StreamExt;
use product_os_request::http_client::header::{
    HeaderMap, HeaderName, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE,
};
use product_os_request::http_client::{HttpClient as Client, StatusCode, Url};
use product_os_request::sse::{SseError, SseOptions, SseStream};
use serde_json::{json, Value};

use crate::error::{ProductOSMcpError, Result};

const MODERN_VERSION: &str = "2026-07-28";
const LEGACY_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26"];
const MAX_RESPONSE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_LIST_PAGES: usize = 256;
const MAX_LIST_BYTES: usize = 64 * 1024 * 1024;
const CLIENT_INFO_META: &str = "io.modelcontextprotocol/clientInfo";
const CLIENT_CAPABILITIES_META: &str = "io.modelcontextprotocol/clientCapabilities";
const PROTOCOL_VERSION_META: &str = "io.modelcontextprotocol/protocolVersion";

#[derive(Debug, Clone)]
enum ProtocolMode {
    Undetermined,
    Modern,
    Legacy {
        version: String,
        session_id: Option<String>,
    },
}

#[derive(Debug, Clone)]
enum HeaderMode<'a> {
    None,
    Modern,
    Legacy {
        version: &'a str,
        session_id: Option<&'a str>,
    },
}

struct HttpEnvelope {
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
    sse_response: Option<Value>,
}

#[derive(Debug, Clone)]
struct ParameterHeader {
    name: String,
    path: Vec<String>,
}

/// Connected MCP server over Streamable HTTP.
pub struct McpStreamableHttpClientSession {
    endpoint: Url,
    client: Client,
    timeout: Duration,
    authorization: Option<HeaderValue>,
    active_request: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    mode: ProtocolMode,
    next_id: u64,
    tool_schemas: HashMap<String, Value>,
}

/// Handle for cancelling the current request on a Streamable HTTP session.
#[derive(Clone)]
pub struct McpStreamableHttpTerminationHandle {
    active_request: Arc<Mutex<Option<Arc<AtomicBool>>>>,
}

impl McpStreamableHttpTerminationHandle {
    /// Cancel the current HTTP request by closing its response stream.
    pub fn terminate(&self) {
        if let Ok(active_request) = self.active_request.lock() {
            if let Some(cancelled) = active_request.as_ref() {
                cancelled.store(true, Ordering::Release);
            }
        }
    }
}

impl McpStreamableHttpClientSession {
    /// Create a client with a finite request timeout and safe endpoint defaults.
    pub fn new(endpoint: &str) -> Result<Self> {
        Self::new_with_timeout(endpoint, Duration::from_secs(180))
    }

    /// Create a client with an explicit per-request timeout.
    pub fn new_with_timeout(endpoint: &str, timeout: Duration) -> Result<Self> {
        Self::new_with_authorization_token(endpoint, timeout, None)
    }

    /// Create a client with an optional bearer token resolved by the owning host.
    pub fn new_with_authorization_token(
        endpoint: &str,
        timeout: Duration,
        token: Option<&str>,
    ) -> Result<Self> {
        if timeout.is_zero() {
            return Err(ProductOSMcpError::Other(
                "remote MCP request timeout must be greater than zero".into(),
            ));
        }
        let endpoint = validate_endpoint(endpoint)?;
        let authorization = token
            .map(|token| {
                if token.trim().is_empty() {
                    return Err(ProductOSMcpError::Other(
                        "remote MCP authorization token is empty".into(),
                    ));
                }
                let mut value =
                    HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| {
                        ProductOSMcpError::Other(
                            "remote MCP authorization token cannot be represented safely".into(),
                        )
                    })?;
                value.set_sensitive(true);
                Ok(value)
            })
            .transpose()?;
        let client = product_os_request::http_client::HttpClient::builder()
            .connect_timeout(timeout.min(Duration::from_secs(20)))
            .timeout(timeout)
            .redirect(product_os_request::RedirectPolicy::None)
            .build()
            .map_err(http_error)?;
        Ok(Self {
            endpoint,
            client,
            timeout,
            authorization,
            active_request: Arc::new(Mutex::new(None)),
            mode: ProtocolMode::Undetermined,
            next_id: 1,
            tool_schemas: HashMap::new(),
        })
    }

    /// Return a handle that cancels the current request without waiting for I/O.
    pub fn termination_handle(&self) -> McpStreamableHttpTerminationHandle {
        McpStreamableHttpTerminationHandle {
            active_request: Arc::clone(&self.active_request),
        }
    }

    /// Fetch and cache the server's advertised tools.
    pub fn list_tools(&mut self) -> Result<Value> {
        self.tool_schemas.clear();
        let mut aggregate = self.list_pages("tools/list", "tools")?;
        let mut valid_tools = Vec::new();
        if let Some(tools) = aggregate.get("tools").and_then(Value::as_array) {
            for tool in tools {
                let Some(name) = tool.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let schema = tool
                    .get("inputSchema")
                    .cloned()
                    .unwrap_or_else(|| json!({"type":"object","properties":{}}));
                if parameter_headers(&schema).is_err() {
                    continue;
                }
                self.tool_schemas.insert(name.to_owned(), schema);
                valid_tools.push(tool.clone());
            }
        }
        aggregate
            .as_object_mut()
            .expect("paginated list result is an object")
            .insert("tools".into(), Value::Array(valid_tools));
        Ok(aggregate)
    }

    /// Fetch and aggregate every page of resources/list.
    pub fn list_resources(&mut self) -> Result<Value> {
        self.list_pages("resources/list", "resources")
    }

    /// Fetch and aggregate every page of prompts/list.
    pub fn list_prompts(&mut self) -> Result<Value> {
        self.list_pages("prompts/list", "prompts")
    }

    fn list_pages(&mut self, method: &str, result_key: &str) -> Result<Value> {
        let first_page = match self.mode.clone() {
            ProtocolMode::Undetermined => self.negotiate(method)?,
            ProtocolMode::Modern => self.call_modern(method, json!({}), None)?,
            ProtocolMode::Legacy { .. } => self.call_legacy(method, json!({}))?,
        };
        let mut aggregate = first_page.clone();
        let mut page = first_page;
        let mut items = Vec::new();
        let mut seen_cursors = HashSet::new();
        let mut total_bytes = 0usize;

        for page_index in 0..MAX_LIST_PAGES {
            let page_bytes = serde_json::to_vec(&page)
                .map_err(|error| ProductOSMcpError::Other(error.to_string()))?
                .len();
            total_bytes = total_bytes.saturating_add(page_bytes);
            if total_bytes > MAX_LIST_BYTES {
                return Err(ProductOSMcpError::Other(format!(
                    "remote MCP {method} exceeded the aggregate size limit"
                )));
            }

            let page_items = page
                .get(result_key)
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    ProductOSMcpError::Other(format!(
                        "remote MCP {method} result did not contain a {result_key} array"
                    ))
                })?;
            items.extend(page_items.iter().cloned());

            let Some(cursor) = page.get("nextCursor") else {
                break;
            };
            let Some(cursor) = cursor.as_str() else {
                return Err(ProductOSMcpError::Other(format!(
                    "remote MCP {method} nextCursor was not a string"
                )));
            };
            if !seen_cursors.insert(cursor.to_owned()) {
                return Err(ProductOSMcpError::Other(format!(
                    "remote MCP {method} repeated a pagination cursor"
                )));
            }
            if page_index + 1 == MAX_LIST_PAGES {
                return Err(ProductOSMcpError::Other(format!(
                    "remote MCP {method} exceeded the page limit"
                )));
            }
            page = match self.mode.clone() {
                ProtocolMode::Modern => {
                    self.call_modern(method, json!({"cursor": cursor}), None)?
                }
                ProtocolMode::Legacy { .. } => {
                    self.call_legacy(method, json!({"cursor": cursor}))?
                }
                ProtocolMode::Undetermined => {
                    return Err(ProductOSMcpError::Other(
                        "remote MCP protocol negotiation did not complete".into(),
                    ));
                }
            };
        }

        let object = aggregate.as_object_mut().ok_or_else(|| {
            ProductOSMcpError::Other(format!("remote MCP {method} result was not an object"))
        })?;
        object.insert(result_key.to_owned(), Value::Array(items));
        object.remove("nextCursor");
        Ok(aggregate)
    }

    /// Invoke one tool using cached HTTP header annotations from tools/list.
    pub fn call_tool(&mut self, name: &str, arguments: Value) -> Result<Value> {
        match self.mode.clone() {
            ProtocolMode::Undetermined => Err(ProductOSMcpError::Other(
                "remote MCP tools must be listed before the first tool call".into(),
            )),
            ProtocolMode::Modern => {
                let headers = self
                    .tool_schemas
                    .get(name)
                    .map(|schema| parameter_headers(schema))
                    .transpose()?
                    .unwrap_or_default();
                self.call_modern(
                    "tools/call",
                    json!({"name": name, "arguments": arguments}),
                    Some((name, &arguments, &headers)),
                )
            }
            ProtocolMode::Legacy { .. } => {
                self.call_legacy("tools/call", json!({"name": name, "arguments": arguments}))
            }
        }
    }

    fn negotiate(&mut self, method: &str) -> Result<Value> {
        let id = self.allocate_id();
        let request = json!({
            "jsonrpc":"2.0",
            "id":id,
            "method":method,
            "params":modern_params(json!({}))
        });
        let envelope = self.send_post(&request, HeaderMode::Modern, method, None, &[])?;
        if envelope.status.is_success() {
            let result = decode_rpc_response(envelope, id)?;
            self.mode = ProtocolMode::Modern;
            return Ok(result);
        }

        let error = parse_json_body(&envelope.body);
        if envelope.status == StatusCode::BAD_REQUEST {
            if let Some((code, data)) = rpc_error_parts(error.as_ref()) {
                if code == -32022 {
                    let supported = data
                        .and_then(|value| value.get("supported"))
                        .and_then(Value::as_array)
                        .map(|versions| {
                            versions
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    if supported.contains(&MODERN_VERSION) {
                        return Err(remote_rpc_error(code));
                    }
                    let legacy = LEGACY_VERSIONS
                        .iter()
                        .find(|version| supported.contains(version));
                    if let Some(version) = legacy {
                        self.initialize_legacy(version)?;
                        return self.call_legacy(method, json!({}));
                    }
                    return Err(ProductOSMcpError::Other(
                        "remote MCP server does not support a compatible protocol version".into(),
                    ));
                }
                if matches!(code, -32020 | -32021) {
                    return Err(remote_rpc_error(code));
                }
            }
        }

        if matches!(
            envelope.status,
            StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
        ) {
            self.initialize_legacy(LEGACY_VERSIONS[0])?;
            return self.call_legacy(method, json!({}));
        }
        Err(http_status_error(envelope.status))
    }

    fn initialize_legacy(&mut self, version: &str) -> Result<()> {
        let id = self.allocate_id();
        let request = json!({
            "jsonrpc":"2.0",
            "id":id,
            "method":"initialize",
            "params":{
                "protocolVersion":version,
                "capabilities":{},
                "clientInfo":{"name":"product-os-mcp-client","version":env!("CARGO_PKG_VERSION")}
            }
        });
        let envelope = self.send_post(&request, HeaderMode::None, "initialize", None, &[])?;
        if !envelope.status.is_success() {
            return Err(http_status_error(envelope.status));
        }
        let session_id = envelope
            .headers
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let result = decode_rpc_response(envelope, id)?;
        let negotiated_version = result
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or(version)
            .to_owned();
        self.mode = ProtocolMode::Legacy {
            version: negotiated_version,
            session_id,
        };
        self.notify_initialized()
    }

    fn notify_initialized(&self) -> Result<()> {
        let request = json!({
            "jsonrpc":"2.0",
            "method":"notifications/initialized",
            "params":{}
        });
        let envelope = self.send_post(
            &request,
            self.active_header_mode(),
            "notifications/initialized",
            None,
            &[],
        )?;
        if envelope.status.is_success() {
            Ok(())
        } else {
            Err(http_status_error(envelope.status))
        }
    }

    fn call_modern(
        &mut self,
        method: &str,
        params: Value,
        call: Option<(&str, &Value, &[ParameterHeader])>,
    ) -> Result<Value> {
        let id = self.allocate_id();
        let mut params = params;
        if let Some(object) = params.as_object_mut() {
            object.insert("_meta".into(), modern_metadata());
        }
        let request = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        let name = call.map(|(name, _, _)| name);
        let parameter_values = call
            .map(|(_, arguments, headers)| extract_parameter_values(arguments, headers))
            .transpose()?
            .unwrap_or_default();
        let envelope = self.send_post(
            &request,
            HeaderMode::Modern,
            method,
            name,
            &parameter_values,
        )?;
        if !envelope.status.is_success() {
            return Err(http_status_error(envelope.status));
        }
        decode_rpc_response(envelope, id)
    }

    fn call_legacy(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.allocate_id();
        let request = json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
        let envelope = self.send_post(&request, self.active_header_mode(), method, None, &[])?;
        if !envelope.status.is_success() {
            return Err(http_status_error(envelope.status));
        }
        decode_rpc_response(envelope, id)
    }

    fn active_header_mode(&self) -> HeaderMode<'_> {
        match &self.mode {
            ProtocolMode::Undetermined | ProtocolMode::Modern => HeaderMode::Modern,
            ProtocolMode::Legacy {
                version,
                session_id,
            } => HeaderMode::Legacy {
                version,
                session_id: session_id.as_deref(),
            },
        }
    }

    fn send_post(
        &self,
        request: &Value,
        mode: HeaderMode<'_>,
        method: &str,
        name: Option<&str>,
        parameters: &[(String, String)],
    ) -> Result<HttpEnvelope> {
        let mut headers = base_headers();
        match mode {
            HeaderMode::None => {}
            HeaderMode::Modern => {
                headers.insert(
                    HeaderName::from_static("mcp-protocol-version"),
                    header_value(MODERN_VERSION)?,
                );
                headers.insert(HeaderName::from_static("mcp-method"), header_value(method)?);
                if let Some(name) = name {
                    headers.insert(HeaderName::from_static("mcp-name"), encoded_header(name)?);
                }
            }
            HeaderMode::Legacy {
                version,
                session_id,
            } => {
                if version >= "2025-06-18" {
                    headers.insert(
                        HeaderName::from_static("mcp-protocol-version"),
                        header_value(version)?,
                    );
                }
                if let Some(session_id) = session_id {
                    headers.insert(
                        HeaderName::from_static("mcp-session-id"),
                        header_value(session_id)?,
                    );
                }
            }
        }
        if let Some(authorization) = &self.authorization {
            headers.insert(AUTHORIZATION, authorization.clone());
        }
        for (key, value) in parameters {
            let name =
                HeaderName::from_bytes(format!("Mcp-Param-{key}").as_bytes()).map_err(|_| {
                    ProductOSMcpError::Other("invalid MCP parameter header name".into())
                })?;
            headers.insert(name, encoded_header(value)?);
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let mut active_request = self.active_request.lock().map_err(|_| {
                ProductOSMcpError::Other("remote MCP cancellation lock poisoned".into())
            })?;
            *active_request = Some(Arc::clone(&cancelled));
        }
        let result = self.send_post_cancellable(request, headers, Arc::clone(&cancelled));
        if let Ok(mut active_request) = self.active_request.lock() {
            if active_request
                .as_ref()
                .is_some_and(|active| Arc::ptr_eq(active, &cancelled))
            {
                *active_request = None;
            }
        }
        result
    }

    fn send_post_cancellable(
        &self,
        request: &Value,
        headers: HeaderMap,
        cancelled: Arc<AtomicBool>,
    ) -> Result<HttpEnvelope> {
        let client = self.client.clone();
        let endpoint = self.endpoint.clone();
        let timeout = self.timeout;
        let request = request.clone();
        let (sender, receiver) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(_) => {
                    let _ = sender.send(Err(ProductOSMcpError::Other(
                        "remote MCP async runtime could not start".into(),
                    )));
                    return;
                }
            };
            let result = runtime.block_on(send_http_request(
                client, endpoint, headers, request, cancelled,
            ));
            let _ = sender.send(result);
        });
        receiver
            .recv_timeout(timeout + Duration::from_secs(1))
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => ProductOSMcpError::Other(
                    "remote MCP HTTP worker exceeded its request deadline".into(),
                ),
                mpsc::RecvTimeoutError::Disconnected => ProductOSMcpError::Other(
                    "remote MCP HTTP worker exited without a response".into(),
                ),
            })?
    }

    fn allocate_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1).max(1);
        id
    }
}

fn validate_endpoint(endpoint: &str) -> Result<Url> {
    let url = Url::parse(endpoint).map_err(|_| {
        ProductOSMcpError::Other("remote MCP endpoint must be a valid absolute URL".into())
    })?;
    if url.username() != ""
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(ProductOSMcpError::Other(
            "remote MCP endpoint must not contain user info, query parameters, or a fragment"
                .into(),
        ));
    }
    let secure = url.scheme() == "https";
    let host = url.host_str().unwrap_or_default();
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host.to_ascii_lowercase().ends_with(".localhost")
        || host
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback());
    if !secure && !(url.scheme() == "http" && loopback) {
        return Err(ProductOSMcpError::Other(
            "remote MCP endpoints must use HTTPS; plain HTTP is allowed only for loopback hosts"
                .into(),
        ));
    }
    Ok(url)
}

fn base_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/json, text/event-stream"),
    );
    headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    headers
}

fn modern_params(mut params: Value) -> Value {
    if let Some(object) = params.as_object_mut() {
        object.insert("_meta".into(), modern_metadata());
    }
    params
}

fn modern_metadata() -> Value {
    json!({
        PROTOCOL_VERSION_META: MODERN_VERSION,
        CLIENT_INFO_META: {
            "name":"product-os-mcp-client",
            "version":env!("CARGO_PKG_VERSION")
        },
        CLIENT_CAPABILITIES_META: {}
    })
}

async fn send_http_request(
    client: Client,
    endpoint: Url,
    headers: HeaderMap,
    request: Value,
    cancelled: Arc<AtomicBool>,
) -> Result<HttpEnvelope> {
    let response = tokio::select! {
        biased;
        _ = wait_for_cancel(Arc::clone(&cancelled)) => return Err(request_cancelled()),
        response = client.post(endpoint).headers(headers).json(&request).send() => {
            response.map_err(http_error)?
        }
    };
    let status = response.status();
    let headers = response.headers().clone();
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES)
    {
        return Err(ProductOSMcpError::Other(
            "remote MCP response exceeded the 4 MiB limit".into(),
        ));
    }
    let is_sse = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("text/event-stream"));
    if status.is_success() && is_sse {
        if let Some(id) = request.get("id").and_then(Value::as_u64) {
            let options = SseOptions {
                max_line_bytes: MAX_RESPONSE_BYTES as usize,
                max_event_bytes: MAX_RESPONSE_BYTES as usize,
                idle_timeout: None,
            };
            let mut events = SseStream::from_response(response, options)
                .map_err(|_| {
                    ProductOSMcpError::Other("remote MCP returned an invalid SSE response".into())
                })?
                .with_byte_limit(MAX_RESPONSE_BYTES as usize);
            loop {
                let event = tokio::select! {
                    biased;
                    _ = wait_for_cancel(Arc::clone(&cancelled)) => return Err(request_cancelled()),
                    event = events.next() => event,
                };
                match event {
                    Some(Ok(event)) => {
                        if let Some(value) = matching_sse_response(&event.data, id) {
                            return Ok(HttpEnvelope {
                                status,
                                headers,
                                body: Vec::new(),
                                sse_response: Some(value),
                            });
                        }
                    }
                    Some(Err(
                        SseError::StreamTooLarge | SseError::LineTooLarge | SseError::EventTooLarge,
                    )) => {
                        return Err(ProductOSMcpError::Other(
                            "remote MCP response exceeded the 4 MiB limit".into(),
                        ));
                    }
                    Some(Err(SseError::Body(error))) => {
                        return Err(ProductOSMcpError::HttpBodyTransport(std::io::Error::other(
                            error.redacted(),
                        )));
                    }
                    Some(Err(_)) => {
                        return Err(ProductOSMcpError::Other(
                            "remote MCP SSE response failed".into(),
                        ))
                    }
                    None => {
                        return Err(ProductOSMcpError::Other(
                            "remote MCP SSE stream ended without the matching response".into(),
                        ))
                    }
                }
            }
        }
    }
    let mut response = response;
    let mut body = Vec::new();
    loop {
        let chunk = tokio::select! {
            biased;
            _ = wait_for_cancel(Arc::clone(&cancelled)) => return Err(request_cancelled()),
            chunk = response.chunk() => chunk.map_err(|error| {
                ProductOSMcpError::HttpBodyTransport(std::io::Error::new(
                    std::io::ErrorKind::Other,
                    error.redacted(),
                ))
            })?,
        };
        let Some(chunk) = chunk else {
            break;
        };
        if body.len().saturating_add(chunk.len()) as u64 > MAX_RESPONSE_BYTES {
            return Err(ProductOSMcpError::Other(
                "remote MCP response exceeded the 4 MiB limit".into(),
            ));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(HttpEnvelope {
        status,
        headers,
        body,
        sse_response: None,
    })
}

async fn wait_for_cancel(cancelled: Arc<AtomicBool>) {
    loop {
        if cancelled.load(Ordering::Acquire) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn request_cancelled() -> ProductOSMcpError {
    ProductOSMcpError::Other("remote MCP request was cancelled".into())
}

fn decode_rpc_response(envelope: HttpEnvelope, request_id: u64) -> Result<Value> {
    let content_type = envelope
        .headers
        .get(product_os_request::http_client::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let response = if content_type.starts_with("text/event-stream") {
        envelope.sse_response.ok_or_else(|| {
            ProductOSMcpError::Other(
                "remote MCP SSE stream ended without the matching response".into(),
            )
        })?
    } else if content_type.starts_with("application/json") {
        parse_json_body(&envelope.body)
            .ok_or_else(|| ProductOSMcpError::Other("remote MCP returned invalid JSON".into()))?
    } else {
        return Err(ProductOSMcpError::Other(
            "remote MCP returned an unsupported content type".into(),
        ));
    };
    if response.get("id").and_then(Value::as_u64) != Some(request_id) {
        return Err(ProductOSMcpError::Other(
            "remote MCP response id did not match the request".into(),
        ));
    }
    if let Some((code, _)) = rpc_error_parts(Some(&response)) {
        return Err(remote_rpc_error(code));
    }
    response
        .get("result")
        .cloned()
        .ok_or_else(|| ProductOSMcpError::Other("remote MCP response omitted result".into()))
}

fn matching_sse_response(data: &str, request_id: u64) -> Option<Value> {
    let value: Value = serde_json::from_str(data).ok()?;
    (value.get("id").and_then(Value::as_u64) == Some(request_id)).then_some(value)
}

fn parse_json_body(body: &[u8]) -> Option<Value> {
    serde_json::from_slice(body).ok()
}

fn rpc_error_parts(value: Option<&Value>) -> Option<(i64, Option<&Value>)> {
    let error = value?.get("error")?;
    Some((error.get("code")?.as_i64()?, error.get("data")))
}

fn remote_rpc_error(code: i64) -> ProductOSMcpError {
    ProductOSMcpError::Other(format!("remote MCP returned JSON-RPC error {code}"))
}

fn http_status_error(status: StatusCode) -> ProductOSMcpError {
    ProductOSMcpError::Other(format!(
        "remote MCP returned HTTP status {}",
        status.as_u16()
    ))
}

fn http_error(error: product_os_request::http_client::HttpError) -> ProductOSMcpError {
    ProductOSMcpError::HttpTransport(error.redacted())
}

fn header_value(value: &str) -> Result<HeaderValue> {
    HeaderValue::from_str(value)
        .map_err(|_| ProductOSMcpError::Other("invalid value for remote MCP HTTP header".into()))
}

fn encoded_header(value: &str) -> Result<HeaderValue> {
    let first_or_last_space = value.chars().next().is_some_and(char::is_whitespace)
        || value.chars().last().is_some_and(char::is_whitespace);
    let safe_plain = value
        .bytes()
        .all(|byte| byte == b'\t' || (0x20..=0x7e).contains(&byte))
        && !first_or_last_space
        && !(value.starts_with("=?base64?") && value.ends_with("?="));
    if safe_plain {
        return header_value(value);
    }
    header_value(&format!("=?base64?{}?=", encode_base64(value.as_bytes())))
}

fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::with_capacity(((input.len() + 2) / 3) * 4);
    for chunk in input.chunks(3) {
        let first = chunk[0];
        let second = *chunk.get(1).unwrap_or(&0);
        let third = *chunk.get(2).unwrap_or(&0);
        output.push(TABLE[(first >> 2) as usize] as char);
        output.push(TABLE[(((first & 0x03) << 4) | (second >> 4)) as usize] as char);
        output.push(if chunk.len() > 1 {
            TABLE[(((second & 0x0f) << 2) | (third >> 6)) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            TABLE[(third & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    output
}

fn parameter_headers(schema: &Value) -> Result<Vec<ParameterHeader>> {
    let mut headers = Vec::new();
    let mut names = HashSet::new();
    inspect_schema(schema, &mut Vec::new(), true, &mut headers, &mut names)?;
    Ok(headers)
}

fn inspect_schema(
    node: &Value,
    path: &mut Vec<String>,
    property_only_path: bool,
    headers: &mut Vec<ParameterHeader>,
    names: &mut HashSet<String>,
) -> Result<()> {
    let Some(object) = node.as_object() else {
        return Ok(());
    };
    if let Some(name) = object.get("x-mcp-header") {
        let name = name.as_str().unwrap_or_default();
        let primitive = object
            .get("type")
            .and_then(Value::as_str)
            .is_some_and(|kind| matches!(kind, "string" | "integer" | "boolean"));
        if !property_only_path || path.is_empty() || !is_header_token(name) || !primitive {
            return Err(ProductOSMcpError::Other(
                "remote MCP tool has an invalid x-mcp-header schema annotation".into(),
            ));
        }
        if !names.insert(name.to_ascii_lowercase()) {
            return Err(ProductOSMcpError::Other(
                "remote MCP tool repeats an x-mcp-header name".into(),
            ));
        }
        headers.push(ParameterHeader {
            name: name.to_owned(),
            path: path.clone(),
        });
    }

    for (key, value) in object {
        if key == "properties" {
            if let Some(properties) = value.as_object() {
                for (property, child) in properties {
                    path.push(property.clone());
                    inspect_schema(child, path, property_only_path, headers, names)?;
                    path.pop();
                }
            }
        } else {
            inspect_nested_annotations(value)?;
        }
    }
    Ok(())
}

fn inspect_nested_annotations(node: &Value) -> Result<()> {
    match node {
        Value::Object(object) => {
            if object.contains_key("x-mcp-header") {
                return Err(ProductOSMcpError::Other(
                    "remote MCP tool places x-mcp-header outside a properties path".into(),
                ));
            }
            for value in object.values() {
                inspect_nested_annotations(value)?;
            }
        }
        Value::Array(values) => {
            for value in values {
                inspect_nested_annotations(value)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn is_header_token(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | 0x60
                        | b'|'
                        | b'~'
                )
        })
}

fn extract_parameter_values(
    arguments: &Value,
    headers: &[ParameterHeader],
) -> Result<Vec<(String, String)>> {
    let mut values = Vec::new();
    for header in headers {
        let mut value = arguments;
        let mut found = true;
        for key in &header.path {
            if let Some(child) = value.get(key) {
                value = child;
            } else {
                found = false;
                break;
            }
        }
        if !found || value.is_null() {
            continue;
        }
        let value = if let Some(value) = value.as_str() {
            value.to_owned()
        } else if let Some(value) = value.as_bool() {
            value.to_string()
        } else if let Some(value) = value.as_i64() {
            const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;
            if !(-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&value) {
                return Err(ProductOSMcpError::Other(
                    "remote MCP integer header value exceeds the safe range".into(),
                ));
            }
            value.to_string()
        } else {
            return Err(ProductOSMcpError::Other(
                "remote MCP x-mcp-header parameter must be a string, integer, or boolean".into(),
            ));
        };
        values.push((header.name.clone(), value));
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    fn read_request(stream: &mut TcpStream) -> (HashMap<String, String>, Value) {
        let mut bytes = Vec::new();
        let (header_end, body_len) = loop {
            let mut chunk = [0u8; 4096];
            let read = stream.read(&mut chunk).expect("request bytes");
            assert!(read > 0, "request closed before headers completed");
            bytes.extend_from_slice(&chunk[..read]);
            if let Some(header_end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                let header_text = std::str::from_utf8(&bytes[..header_end]).expect("HTTP headers");
                let body_len = header_text
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().expect("content length"))
                    })
                    .unwrap_or(0);
                if bytes.len() >= header_end + 4 + body_len {
                    break (header_end, body_len);
                }
            }
        };
        let header_text = std::str::from_utf8(&bytes[..header_end]).expect("HTTP headers");
        let headers = header_text
            .lines()
            .skip(1)
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.to_ascii_lowercase(), value.trim().to_owned()))
            .collect();
        let body = serde_json::from_slice(&bytes[header_end + 4..header_end + 4 + body_len])
            .expect("JSON-RPC request body");
        (headers, body)
    }

    fn respond(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8], extra: &str) {
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n",
            body.len()
        )
        .expect("write response headers");
        stream.write_all(body).expect("write response body");
        stream.flush().expect("flush response");
    }

    fn accept_request(listener: &TcpListener) -> (TcpStream, HashMap<String, String>, Value) {
        let (mut stream, _) = listener.accept().expect("accept client");
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .expect("set request timeout");
        let (headers, body) = read_request(&mut stream);
        (stream, headers, body)
    }

    #[test]
    fn rejects_insecure_non_loopback_endpoints_and_url_credentials() {
        assert!(validate_endpoint("http://example.com/mcp").is_err());
        assert!(validate_endpoint("https://user:pass@example.com/mcp").is_err());
        assert!(validate_endpoint("https://example.com/mcp?token=secret").is_err());
        assert!(validate_endpoint("http://127.0.0.1:3000/mcp").is_ok());
        assert!(validate_endpoint("https://example.com/mcp").is_ok());
    }

    #[test]
    fn encodes_header_values_that_are_not_safe_plain_ascii() {
        assert_eq!(encoded_header("workspace-1").unwrap(), "workspace-1");
        assert_eq!(
            encoded_header("Hello, 世界").unwrap(),
            "=?base64?SGVsbG8sIOS4lueVjA==?="
        );
        assert_eq!(
            encoded_header("=?base64?literal?=").unwrap(),
            "=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?="
        );
    }

    #[test]
    fn validates_and_extracts_custom_parameter_headers() {
        let schema = json!({
            "type":"object",
            "properties":{
                "region":{"type":"string","x-mcp-header":"Region"},
                "nested":{"type":"object","properties":{
                    "enabled":{"type":"boolean","x-mcp-header":"Enabled"}
                }}
            }
        });
        let headers = parameter_headers(&schema).unwrap();
        assert_eq!(
            extract_parameter_values(
                &json!({"region":"us-west1","nested":{"enabled":true}}),
                &headers
            )
            .unwrap(),
            vec![
                ("Enabled".into(), "true".into()),
                ("Region".into(), "us-west1".into())
            ]
        );
        let invalid = json!({
            "type":"object",
            "properties":{"values":{"type":"array","items":{
                "type":"string","x-mcp-header":"Value"
            }}}
        });
        assert!(parameter_headers(&invalid).is_err());
    }

    #[test]
    fn matches_request_scoped_sse_and_ignores_progress_events() {
        assert!(
            matching_sse_response(r#"{"jsonrpc":"2.0","method":"notifications/progress"}"#, 7)
                .is_none()
        );
        assert!(matching_sse_response(r#"{"jsonrpc":"2.0","id":8,"result":{}}"#, 7).is_none());
        assert_eq!(
            matching_sse_response(r#"{"jsonrpc":"2.0","id":7,"result":{"tools":[]}}"#, 7).unwrap()
                ["id"],
            7
        );
    }

    #[test]
    fn returns_matching_sse_response_before_the_stream_closes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _, request) = accept_request(&listener);
            assert_eq!(request["method"], "tools/list");
            let id = request["id"].as_u64().unwrap();
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nTransfer-Encoding: chunked\r\nConnection: keep-alive\r\n\r\n").unwrap();
            let data = format!(
                ": ping\r\n\r\ndata: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}}\n\ndata: {{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"tools\":[]}}}}\n\n"
            );
            for part in data.as_bytes().chunks(7) {
                write!(stream, "{:x}\r\n", part.len()).unwrap();
                stream.write_all(part).unwrap();
                stream.write_all(b"\r\n").unwrap();
            }
            stream.flush().unwrap();
            let mut byte = [0];
            assert!(matches!(stream.read(&mut byte), Ok(0) | Err(_)));
        });
        let mut session = McpStreamableHttpClientSession::new_with_timeout(
            &format!("http://{address}/mcp"),
            Duration::from_secs(3),
        )
        .unwrap();
        assert_eq!(session.list_tools().unwrap()["tools"], json!([]));
        server.join().unwrap();
    }

    #[test]
    fn performs_latest_stateless_http_calls_and_mirrors_annotated_parameters() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test endpoint");
        let address = listener.local_addr().expect("test address");
        let server = thread::spawn(move || {
            let (mut stream, headers, request) = accept_request(&listener);
            assert_eq!(headers["mcp-protocol-version"], MODERN_VERSION);
            assert_eq!(headers["mcp-method"], "tools/list");
            assert_eq!(headers["authorization"], "Bearer test-token");
            assert_eq!(
                request["params"]["_meta"][PROTOCOL_VERSION_META],
                MODERN_VERSION
            );
            let id = request["id"].as_u64().unwrap();
            let body = serde_json::to_vec(&json!({
                "jsonrpc":"2.0",
                "id":id,
                "result":{"tools":[{
                    "name":"search",
                    "inputSchema":{"type":"object","properties":{
                        "query":{"type":"string"},
                        "greeting":{"type":"string","x-mcp-header":"Greeting"}
                    }}
                }]}
            }))
            .unwrap();
            respond(&mut stream, "200 OK", "application/json", &body, "");

            let (mut stream, headers, request) = accept_request(&listener);
            assert_eq!(headers["mcp-protocol-version"], MODERN_VERSION);
            assert_eq!(headers["mcp-method"], "tools/call");
            assert_eq!(headers["mcp-name"], "search");
            assert_eq!(headers["authorization"], "Bearer test-token");
            assert_eq!(
                headers["mcp-param-greeting"],
                "=?base64?SGVsbG8sIOS4lueVjA==?="
            );
            assert_eq!(request["params"]["arguments"]["greeting"], "Hello, 世界");
            let id = request["id"].as_u64().unwrap();
            let body = serde_json::to_vec(&json!({
                "jsonrpc":"2.0","id":id,"result":{"content":[{"type":"text","text":"ok"}]}
            }))
            .unwrap();
            respond(&mut stream, "200 OK", "application/json", &body, "");
        });

        let mut session = McpStreamableHttpClientSession::new_with_authorization_token(
            &format!("http://{address}/mcp"),
            Duration::from_secs(3),
            Some("test-token"),
        )
        .expect("create authenticated HTTP client");
        let listed = session.list_tools().expect("list tools");
        assert_eq!(listed["tools"].as_array().unwrap().len(), 1);
        let called = session
            .call_tool("search", json!({"query":"otters","greeting":"Hello, 世界"}))
            .expect("call tool");
        assert_eq!(called["content"][0]["text"], "ok");
        server.join().expect("server thread");
    }

    #[test]
    fn cancels_an_in_flight_streamable_http_response() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test endpoint");
        let address = listener.local_addr().expect("test address");
        let (streaming_tx, streaming_rx) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut stream, _, request) = accept_request(&listener);
            let id = request["id"].as_u64().unwrap();
            let body = serde_json::to_vec(&json!({
                "jsonrpc":"2.0","id":id,"result":{"tools":[{"name":"slow","inputSchema":{"type":"object"}}]}
            }))
            .unwrap();
            respond(&mut stream, "200 OK", "application/json", &body, "");

            let (mut stream, _, request) = accept_request(&listener);
            assert_eq!(request["method"], "tools/call");
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: keep-alive\r\n\r\n8\r\n: ping\n\n\r\n",
                )
                .expect("write partial SSE response");
            stream.flush().expect("flush partial SSE response");
            streaming_tx.send(()).expect("signal streaming response");
            let mut byte = [0u8; 1];
            let read = stream.read(&mut byte);
            assert!(matches!(read, Ok(0) | Err(_)), "client kept response open");
        });

        let mut session = McpStreamableHttpClientSession::new_with_timeout(
            &format!("http://{address}/mcp"),
            Duration::from_secs(30),
        )
        .expect("create HTTP client");
        session.list_tools().expect("list tools");
        let terminator = session.termination_handle();
        let caller = thread::spawn(move || session.call_tool("slow", json!({})));
        streaming_rx
            .recv_timeout(Duration::from_secs(3))
            .expect("server began streaming");
        let cancel_started = std::time::Instant::now();
        terminator.terminate();
        let error = caller
            .join()
            .expect("HTTP caller thread")
            .expect_err("cancelled call must return an error");
        assert!(error.to_string().contains("request was cancelled"));
        assert!(cancel_started.elapsed() < Duration::from_secs(1));
        server.join().expect("server thread");
    }

    #[test]
    fn falls_back_to_legacy_streamable_http_and_carries_session_headers() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test endpoint");
        let address = listener.local_addr().expect("test address");
        let server = thread::spawn(move || {
            let (mut stream, headers, request) = accept_request(&listener);
            assert_eq!(headers["mcp-protocol-version"], MODERN_VERSION);
            assert_eq!(request["method"], "tools/list");
            let body = serde_json::to_vec(&json!({
                "jsonrpc":"2.0","id":request["id"],"error":{"code":-32600,"message":"legacy server"}
            }))
            .unwrap();
            respond(
                &mut stream,
                "400 Bad Request",
                "application/json",
                &body,
                "",
            );

            let (mut stream, headers, request) = accept_request(&listener);
            assert_eq!(request["method"], "initialize");
            assert!(!headers.contains_key("mcp-protocol-version"));
            let body = serde_json::to_vec(&json!({
                "jsonrpc":"2.0",
                "id":request["id"],
                "result":{"protocolVersion":"2025-11-25","capabilities":{},"serverInfo":{"name":"fixture","version":"1"}}
            }))
            .unwrap();
            respond(
                &mut stream,
                "200 OK",
                "application/json",
                &body,
                "Mcp-Session-Id: test-session\r\n",
            );

            let (mut stream, headers, request) = accept_request(&listener);
            assert_eq!(request["method"], "notifications/initialized");
            assert_eq!(headers["mcp-session-id"], "test-session");
            assert_eq!(headers["mcp-protocol-version"], "2025-11-25");
            respond(&mut stream, "202 Accepted", "application/json", b"", "");

            let (mut stream, headers, request) = accept_request(&listener);
            assert_eq!(request["method"], "tools/list");
            assert_eq!(headers["mcp-session-id"], "test-session");
            assert_eq!(headers["mcp-protocol-version"], "2025-11-25");
            let body = serde_json::to_vec(&json!({
                "jsonrpc":"2.0","id":request["id"],"result":{"tools":[]}
            }))
            .unwrap();
            respond(&mut stream, "200 OK", "application/json", &body, "");
        });

        let mut session = McpStreamableHttpClientSession::new(&format!("http://{address}/mcp"))
            .expect("create HTTP client");
        assert_eq!(
            session.list_tools().expect("legacy tools/list")["tools"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        server.join().expect("server thread");
    }
}
