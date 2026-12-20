use regex::Regex;
use std::collections::HashMap;
use std::fs;
use std::fs::File;
use std::io::Read;
use std::str::FromStr;
use std::sync::Arc;

use flate2::Compression;
use std::io::prelude::*;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::config::{default_bootstrap_html, NetworkProxy, NetworkProxyManipulatorAction};
use async_trait::async_trait;
use chrono::Utc;
use parking_lot::Mutex;
use product_os_random::RandomGenerator;
use product_os_server::{BeforeResult, ProductOSMiddleware, ProductOSMiddlewareAsync, RequestData};
use product_os_server::{BodyBytes as Body, Request, Response};
use serde_json::Value;

use product_os_request::Full;
use product_os_request::{
    HeaderMap, HeaderName, HeaderValue, Method, ProductOSClient, ProductOSResponse, StatusCode, Uri,
};
use product_os_server::{BodyBytes, Bytes};

use crate::automation_attribution::{is_masked_route_segment, WS_ROUTE_PREFIX};

/// True for the MITM bootstrap HTML shell (`/` or client route root), not script subpaths.
fn is_bootstrap_shell_path(path: &str) -> bool {
    if path.is_empty() || path == "/" {
        return true;
    }
    let trimmed = path.trim_end_matches('/');
    let segment = trimmed.strip_prefix('/').unwrap_or(trimmed);
    if segment.contains('/') {
        return false;
    }
    if segment == "favicon.ico" {
        return false;
    }
    segment.starts_with(WS_ROUTE_PREFIX)
        || segment.starts_with("ws-")
        || is_masked_route_segment(segment)
}

/// True when the client is requesting a WebSocket upgrade (not the bootstrap HTML shell).
fn is_websocket_upgrade_request(headers: &HeaderMap) -> bool {
    let upgrade = headers
        .get("upgrade")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !upgrade.eq_ignore_ascii_case("websocket") {
        return false;
    }
    headers.contains_key("sec-websocket-key")
}

fn local_file_content_type(path: &std::path::Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "html" | "htm" | "xhtml" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "txt" | "md" | "markdown" | "log" => "text/plain; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "pdf" => "application/pdf",
        "wasm" => "application/wasm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// Preserve explicit scheme; otherwise infer from port (443 → https, everything else → http).
fn infer_request_scheme(uri: &Uri) -> &'static str {
    if let Some(scheme) = uri.scheme_str() {
        return match scheme {
            "https" | "wss" => "https",
            _ => "http",
        };
    }
    match uri.port_u16() {
        Some(443) => "https",
        _ => "http",
    }
}

fn infer_request_scheme_from_host(host: &str) -> &'static str {
    // `Host` is an authority, not a hostname: it can include a custom port or an
    // IPv6 literal. Parse it instead of splitting on `:`, which would turn
    // `[::1]:4173` into `[` and can lose the relationship between host and port.
    let parsed = url::Url::parse(&format!("http://{host}/"));
    if let Ok(url) = parsed {
        match url.host_str() {
            Some(crate::virtual_hosts::BOOTSTRAP_HOST)
            | Some(crate::virtual_hosts::LOGIN_HOST)
            | Some(crate::virtual_hosts::COLLECT_HOST) => return "https",
            Some(host) if crate::local_file_registry::is_local_file_host(host) => return "https",
            _ if url.port_or_known_default() == Some(443) => return "https",
            _ => {}
        }
    }
    // Keep the prior conservative default for malformed Host headers.
    "http"
}

/// The proxy may inject or rewrite HTML responses. Forwarding browser compression
/// preferences makes upstream servers return compressed bodies, which must then be
/// decoded and re-encoded before they can be safely modified. In practice that path
/// can cause the proxy connection to close without a response for Chrome requests.
/// Request an identity body from upstream instead; the browser can still negotiate
/// compression normally for traffic that bypasses this rewriting proxy.
fn force_identity_upstream_encoding(headers: &mut HeaderMap) {
    headers.remove("accept-encoding");
}

/// Reconstruct an absolute URL for middleware logic when the inbound URI omits a scheme.
///
/// WebSocket upgrades and some proxy paths arrive as path-only (`/ws-segment`) with the
/// authority in the `Host` header. Prefixing those with `https://` alone yields
/// `https:///path`, which is invalid and previously panicked in `before()`.
fn ensure_request_uri_has_scheme(
    uri: &Uri,
    uri_string: &str,
    host_header: Option<&str>,
) -> Option<String> {
    if uri_string.contains("://") {
        return Some(uri_string.to_string());
    }
    if uri.host().is_some() {
        return Some(format!("{}://{}", infer_request_scheme(uri), uri_string));
    }
    if let Some(host) = host_header.filter(|h| !h.is_empty()) {
        let path = if uri_string.starts_with('/') {
            uri_string.to_string()
        } else if uri_string.is_empty() {
            "/".to_string()
        } else {
            format!("/{uri_string}")
        };
        let scheme = infer_request_scheme_from_host(host);
        return Some(format!("{scheme}://{host}{path}"));
    }
    if !uri_string.is_empty() && !uri_string.starts_with('/') {
        return Some(format!("{}://{}", infer_request_scheme(uri), uri_string));
    }
    None
}

use crate::automation_navigation::{
    append_window_id_to_url, propagate_window_id_on_redirect, resolve_outbound_window_id,
    NavigationWindowRegistry, UNKNOWN_BROWSER,
};
use crate::cache::Cache;
use crate::BrowserHelper;
use crate::BrowserNetworkObserver;
use product_os_security::certificates::Certificates;
use product_os_store::ProductOSKeyValueStore;
use product_os_utilities::ProductOSError;
use serde::{Deserialize, Serialize};

#[derive(Debug)]
enum ContentConfigurationKind {
    Replacer,
    Injector,
}

#[derive(Debug)]
enum ContentConfiguration {
    Replacer(NetworkProxyContentReplacers),
    Injector(NetworkProxyContentInjectors),
}

#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NetworkProxyContentInjectors {
    pub source: String,
    pub base_relative: bool,
    pub find: String,
    pub inject: String,
}

#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NetworkProxyContentReplacers {
    pub content_type_matcher: String,
    pub finder: String,
    pub replace: String,
    pub limit: usize,
}

#[derive(Clone)]
pub struct BrowserProxyMiddlewareHandler {
    content_filter: Regex,
    content_matcher: Regex,

    url_filter: Regex,
    extension_filter: Regex,

    content_replacer_matchers: HashMap<String, (Regex, Regex, String, usize)>,
    content_injector_matchers: HashMap<String, (String, String, String)>,

    content_security_policy_manipulator_matchers: HashMap<
        String,
        (
            String,
            Regex,
            NetworkProxyManipulatorAction,
            Option<String>,
            Option<String>,
            Option<String>,
        ),
    >,
    request_header_manipulator_matchers: HashMap<
        String,
        (
            String,
            Regex,
            NetworkProxyManipulatorAction,
            Option<String>,
            Option<String>,
            Option<String>,
        ),
    >,
    response_header_manipulator_matchers: HashMap<
        String,
        (
            String,
            Regex,
            NetworkProxyManipulatorAction,
            Option<String>,
            Option<String>,
            Option<String>,
        ),
    >,

    config: NetworkProxy,

    requester: product_os_request::ProductOSRequestClient,
    proxy_cache: Cache,

    key_value_store: Arc<ProductOSKeyValueStore>,

    navigation_registry: NavigationWindowRegistry,

    bootstrap_host_registry: crate::virtual_hosts::BootstrapHostRegistry,
    local_file_registry: crate::local_file_registry::LocalFileRegistry,

    helpers: Arc<Mutex<Vec<Arc<dyn BrowserHelper>>>>,
    network_observer: Option<Arc<dyn BrowserNetworkObserver>>,
    pending_network_requests: Arc<Mutex<HashMap<String, Vec<PendingNetworkRequest>>>>,
}

struct PendingNetworkRequest {
    browser_id: String,
    method: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    started_at_ms: u128,
    started_at: Instant,
}

impl BrowserProxyMiddlewareHandler {
    pub(crate) fn new(
        proxy_config: NetworkProxy,
        key_value_store: Arc<ProductOSKeyValueStore>,
        _ca_certificate: Certificates,
        helpers: Arc<Mutex<Vec<Arc<dyn BrowserHelper>>>>,
        navigation_registry: NavigationWindowRegistry,
        bootstrap_host_registry: crate::virtual_hosts::BootstrapHostRegistry,
        local_file_registry: crate::local_file_registry::LocalFileRegistry,
        network_observer: Option<Arc<dyn BrowserNetworkObserver>>,
    ) -> Self {
        // Setup filters, matchers and injectors
        let content_matcher = Regex::new(proxy_config.content_matcher.as_str()).unwrap();
        let content_filter = Regex::new(proxy_config.content_filter.as_str()).unwrap();

        let cache_matcher = Regex::new(proxy_config.cache_matcher.as_str()).unwrap();

        let url_filter_config = proxy_config.url_filter.to_owned();
        let url_filter = Regex::new(format!("(?i)({url_filter_config})(?-i)").as_str()).unwrap();

        let extension_filter_config = proxy_config.extension_filter.to_owned();
        let extension_filter =
            Regex::new(format!("(?i)[.]({extension_filter_config})(?-i)").as_str()).unwrap();

        let mut content_replacer_matchers = HashMap::new();
        match &proxy_config.content_replacers {
            None => {}
            Some(files) => {
                for key in files {
                    if let Ok(configuration) = BrowserProxyMiddlewareHandler::import_configuration(
                        &proxy_config,
                        key.as_str(),
                        ContentConfigurationKind::Replacer,
                    ) {
                        let mut counter = 0;
                        for conf in configuration {
                            match conf {
                                ContentConfiguration::Replacer(c) => {
                                    let mut identifier = key.to_string();
                                    identifier.push('_');
                                    identifier.push_str(&counter.to_string());

                                    content_replacer_matchers.insert(
                                        identifier,
                                        (
                                            Regex::new(c.content_type_matcher.as_str()).unwrap(),
                                            Regex::new(c.finder.as_str()).unwrap(),
                                            c.replace,
                                            c.limit,
                                        ),
                                    );
                                    counter += 1;
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }

        let mut content_injector_matchers = HashMap::new();
        match &proxy_config.content_injectors {
            None => {}
            Some(files) => {
                for key in files {
                    if let Ok(configuration) = BrowserProxyMiddlewareHandler::import_configuration(
                        &proxy_config,
                        key.as_str(),
                        ContentConfigurationKind::Injector,
                    ) {
                        let mut counter = 0;
                        for conf in configuration {
                            match conf {
                                ContentConfiguration::Injector(c) => {
                                    let mut file_path = String::new();
                                    if c.base_relative {
                                        let relative_path =
                                            match crate::engine::paths::relative_path_root() {
                                                Ok(path) => path,
                                                Err(_err) => {
                                                    continue;
                                                }
                                            };

                                        file_path.push_str(relative_path.as_str());
                                        file_path.push('/');
                                    }
                                    file_path.push_str(c.source.as_str());

                                    match File::open(file_path.clone()) {
                                        Ok(mut file) => {
                                            let mut data = String::new();
                                            match file.read_to_string(&mut data) {
                                                Ok(_) => {
                                                    let mut identifier = key.to_string();
                                                    identifier.push('_');
                                                    identifier.push_str(&counter.to_string());

                                                    content_injector_matchers.insert(
                                                        identifier,
                                                        (data, c.find, c.inject),
                                                    );
                                                    counter += 1;
                                                }
                                                Err(_e) => {}
                                            }
                                        }
                                        Err(_e) => {}
                                    };
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }

        let mut content_security_policy_manipulator_matchers = HashMap::new();
        for (key, replacer) in proxy_config.content_security_policy_manipulators.clone() {
            match replacer.directive_name_matcher {
                Some(name_matcher) => {
                    content_security_policy_manipulator_matchers.insert(
                        key,
                        (
                            String::from("name"),
                            Regex::new(name_matcher.as_str()).unwrap(),
                            replacer.action,
                            replacer.name,
                            replacer.value,
                            replacer.value_match,
                        ),
                    );
                }
                None => match replacer.directive_value_matcher {
                    Some(value_matcher) => {
                        content_security_policy_manipulator_matchers.insert(
                            key,
                            (
                                String::from("value"),
                                Regex::new(value_matcher.as_str()).unwrap(),
                                replacer.action,
                                replacer.name,
                                replacer.value,
                                replacer.value_match,
                            ),
                        );
                    }
                    None => {
                        content_security_policy_manipulator_matchers.insert(
                            key,
                            (
                                String::from("none"),
                                Regex::new("").unwrap(),
                                replacer.action,
                                replacer.name,
                                replacer.value,
                                replacer.value_match,
                            ),
                        );
                    }
                },
            }
        }

        let mut request_header_manipulator_matchers = HashMap::new();
        for (key, replacer) in proxy_config.request_header_manipulators.clone() {
            match replacer.header_name_matcher {
                Some(name_matcher) => {
                    request_header_manipulator_matchers.insert(
                        key,
                        (
                            String::from("name"),
                            Regex::new(name_matcher.as_str()).unwrap(),
                            replacer.action,
                            replacer.name,
                            replacer.value,
                            replacer.value_match,
                        ),
                    );
                }
                None => match replacer.header_value_matcher {
                    Some(value_matcher) => {
                        request_header_manipulator_matchers.insert(
                            key,
                            (
                                String::from("value"),
                                Regex::new(value_matcher.as_str()).unwrap(),
                                replacer.action,
                                replacer.name,
                                replacer.value,
                                replacer.value_match,
                            ),
                        );
                    }
                    None => {
                        request_header_manipulator_matchers.insert(
                            key,
                            (
                                String::from("none"),
                                Regex::new("").unwrap(),
                                replacer.action,
                                replacer.name,
                                replacer.value,
                                replacer.value_match,
                            ),
                        );
                    }
                },
            }
        }

        let mut response_header_manipulator_matchers = HashMap::new();
        for (key, replacer) in proxy_config.response_header_manipulators.clone() {
            match replacer.header_name_matcher {
                Some(name_matcher) => {
                    response_header_manipulator_matchers.insert(
                        key,
                        (
                            String::from("name"),
                            Regex::new(name_matcher.as_str()).unwrap(),
                            replacer.action,
                            replacer.name,
                            replacer.value,
                            replacer.value_match,
                        ),
                    );
                }
                None => match replacer.header_value_matcher {
                    Some(value_matcher) => {
                        response_header_manipulator_matchers.insert(
                            key,
                            (
                                String::from("value"),
                                Regex::new(value_matcher.as_str()).unwrap(),
                                replacer.action,
                                replacer.name,
                                replacer.value,
                                replacer.value_match,
                            ),
                        );
                    }
                    None => {
                        response_header_manipulator_matchers.insert(
                            key,
                            (
                                String::from("none"),
                                Regex::new("").unwrap(),
                                replacer.action,
                                replacer.name,
                                replacer.value,
                                replacer.value_match,
                            ),
                        );
                    }
                },
            }
        }

        let mut request_setup = product_os_request::ProductOSRequester::new();
        request_setup.set_connect_timeout(proxy_config.connect_timeout);
        request_setup.set_timeout(proxy_config.request_timeout);
        request_setup.force_secure(false);

        let mut requester = product_os_request::ProductOSRequestClient::new();
        requester.build(&request_setup);

        // proxy.setReadBandwidthLimit(Long.MaxValue)
        // proxy.setWriteBandwidthLimit(Long.MaxValue)

        let proxy_cache = Cache::new(
            proxy_config.enable_cache,
            cache_matcher,
            proxy_config.cache_size,
            key_value_store.clone(),
        );

        Self {
            content_matcher,
            content_filter,

            url_filter,
            extension_filter,

            content_replacer_matchers,
            content_injector_matchers,

            content_security_policy_manipulator_matchers,
            request_header_manipulator_matchers,
            response_header_manipulator_matchers,

            config: proxy_config,
            requester,
            proxy_cache,

            key_value_store,
            navigation_registry,
            bootstrap_host_registry,
            local_file_registry,

            helpers,
            network_observer,
            pending_network_requests: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn add_helper(&self, helper: Arc<dyn BrowserHelper>) {
        match self.helpers.try_lock_for(Duration::from_secs(10)) {
            None => (),
            Some(mut helpers) => helpers.push(helper.clone()),
        }
    }

    /// Serve the MITM-forged bootstrap HTML shell with automation script injection.
    async fn serve_bootstrap_page(
        &self,
        _host_label: &str,
        method: &Method,
        headers: &product_os_request::HeaderMap,
        request_uri: &Uri,
    ) -> BeforeResult {
        let mut contents = default_bootstrap_html().to_string();
        let mut status = StatusCode::OK;
        let mut resp_headers = product_os_request::HeaderMap::new();
        resp_headers.insert(
            "content-type",
            HeaderValue::from_static("text/html; charset=utf-8"),
        );

        let request_data = RequestData {
            method: method.clone(),
            headers: headers.clone(),
            uri: request_uri.clone(),
        };

        match self.helpers.try_lock_for(Duration::from_secs(10)) {
            None => (),
            Some(helpers) => {
                for helper in helpers.iter() {
                    let _ = helper
                        .alter_text_response(
                            &mut status,
                            &mut resp_headers,
                            &mut contents,
                            &request_data,
                        )
                        .await;
                }
            }
        }
        let mut builder = Response::builder().status(status);
        for (name, value) in resp_headers.iter() {
            builder = builder.header(name, value);
        }
        BeforeResult::Bypass(builder.body(Body::from(contents)).unwrap())
    }

    /// Serve an explicitly registered local file through the browser's intercepted HTTPS proxy.
    async fn serve_local_file(
        &self,
        host: &str,
        path: &str,
        method: &Method,
        headers: &product_os_request::HeaderMap,
        request_uri: &Uri,
    ) -> BeforeResult {
        if *method != Method::GET && *method != Method::HEAD {
            return BeforeResult::Bypass(
                Response::builder()
                    .status(StatusCode::METHOD_NOT_ALLOWED)
                    .header("allow", "GET, HEAD")
                    .body(Body::empty())
                    .unwrap(),
            );
        }

        let Some(file_path) = self.local_file_registry.resolve(host, path) else {
            return BeforeResult::Bypass(
                Response::builder()
                    .status(StatusCode::NOT_FOUND)
                    .header("content-type", "text/plain; charset=utf-8")
                    .header("x-content-type-options", "nosniff")
                    .body(Body::from("Local file not found"))
                    .unwrap(),
            );
        };

        let body = if *method == Method::HEAD {
            Body::empty()
        } else {
            match tokio::fs::read(&file_path).await {
                Ok(contents) => Body::from(contents),
                Err(_) => {
                    return BeforeResult::Bypass(
                        Response::builder()
                            .status(StatusCode::NOT_FOUND)
                            .header("content-type", "text/plain; charset=utf-8")
                            .header("x-content-type-options", "nosniff")
                            .body(Body::from("Local file not found"))
                            .unwrap(),
                    )
                }
            }
        };
        let response = Response::builder()
            .status(StatusCode::OK)
            .header("content-type", local_file_content_type(&file_path))
            .header("x-content-type-options", "nosniff")
            .body(body)
            .unwrap();

        self.inject_automation_scripts_into_bypass(
            BeforeResult::Bypass(response),
            method,
            headers,
            request_uri,
        )
        .await
    }

    /// Helper bypass responses (e.g. collect/login handoff forms) skip the normal `after()` path.
    /// `alter_text_response` still runs so bootstrap startup pages get scripts; collect.local and
    /// login.local return early without injection (static user-facing HTML).
    async fn inject_automation_scripts_into_bypass(
        &self,
        bypass: BeforeResult,
        method: &Method,
        request_headers: &product_os_request::HeaderMap,
        request_uri: &Uri,
    ) -> BeforeResult {
        let BeforeResult::Bypass(mut response) = bypass else {
            return bypass;
        };

        // Terminal agent-network mock responses are complete synthetic origin responses, not
        // helper documents. Remove the internal marker and preserve their body untouched.
        if response
            .headers()
            .get("x-product-os-skip-automation-injection")
            .and_then(|value| value.to_str().ok())
            == Some("1")
        {
            response
                .headers_mut()
                .remove("x-product-os-skip-automation-injection");
            return BeforeResult::Bypass(response);
        }

        let content_type_html = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .map(|ct| ct.contains("text/html"))
            .unwrap_or(false);
        if !content_type_html {
            return BeforeResult::Bypass(response);
        }

        let status = response.status();
        let mut resp_headers = response.headers().clone();
        let body = response.into_body();
        let body_bytes = match body.convert_to_bytes().await {
            Ok(b) => b,
            Err(_err) => {
                // A peer may reset an HTTP/2 stream after headers have been received. The
                // response is no longer injectable, but it must not take the proxy down or be
                // converted into a misleading successful empty document.
                resp_headers.remove("content-length");
                let mut builder = Response::builder().status(status);
                for (name, value) in resp_headers.iter() {
                    builder = builder.header(name, value);
                }
                return BeforeResult::Bypass(builder.body(Body::empty()).unwrap());
            }
        };
        let mut contents = match String::from_utf8(body_bytes.to_vec()) {
            Ok(s) => s,
            Err(_) => {
                let mut builder = Response::builder().status(status);
                for (name, value) in resp_headers.iter() {
                    builder = builder.header(name, value);
                }
                return BeforeResult::Bypass(builder.body(Body::from(body_bytes)).unwrap());
            }
        };

        let mut status_mut = status;
        let request_data = RequestData {
            method: method.clone(),
            headers: request_headers.clone(),
            uri: request_uri.clone(),
        };

        match self.helpers.try_lock_for(Duration::from_secs(10)) {
            None => (),
            Some(helpers) => {
                for helper in helpers.iter() {
                    let _ = helper
                        .alter_text_response(
                            &mut status_mut,
                            &mut resp_headers,
                            &mut contents,
                            &request_data,
                        )
                        .await;
                }
            }
        }
        let mut builder = Response::builder().status(status_mut);
        for (name, value) in resp_headers.iter() {
            builder = builder.header(name, value);
        }
        BeforeResult::Bypass(builder.body(Body::from(contents)).unwrap())
    }

    async fn compress_none(&self, content_bytes: &[u8]) -> Result<Vec<u8>, ()> {
        Ok(content_bytes.to_vec())
    }

    async fn compress_gzip(&self, content_bytes: &[u8]) -> Result<Vec<u8>, ()> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), Compression::default());
        if let Err(_e) = encoder.write_all(content_bytes) {
            return Err(());
        }
        match encoder.finish() {
            Ok(compressed_bytes) => Ok(compressed_bytes),
            Err(_) => Err(()),
        }
    }

    async fn compress_brotli(&self, content_bytes: &[u8]) -> Result<Vec<u8>, ()> {
        let mut compressed_bytes = Vec::new();
        {
            let mut encoder = brotli::CompressorWriter::new(&mut compressed_bytes, 4096, 6, 22);
            if let Err(_e) = encoder.write_all(content_bytes) {
                return Err(());
            }
            if let Err(_e) = encoder.flush() {
                return Err(());
            }
        }
        Ok(compressed_bytes)
    }

    async fn compress_zstd(&self, content_bytes: &[u8]) -> Result<Vec<u8>, ()> {
        match zstd::encode_all(content_bytes, 3) {
            Ok(compressed_bytes) => Ok(compressed_bytes),
            Err(_error) => Err(()),
        }
    }

    async fn compress(&self, content_bytes: &[u8], method: &str) -> Result<Vec<u8>, ()> {
        match method {
            "gzip" => match self.compress_gzip(content_bytes).await {
                Ok(result) => Ok(result),
                Err(_) => self.compress_none(content_bytes).await,
            },
            "br" => match self.compress_brotli(content_bytes).await {
                Ok(result) => Ok(result),
                Err(_) => match self.compress_gzip(content_bytes).await {
                    Ok(result) => Ok(result),
                    Err(_) => self.compress_none(content_bytes).await,
                },
            },
            "zstd" => match self.compress_zstd(content_bytes).await {
                Ok(result) => Ok(result),
                Err(_) => match self.compress_gzip(content_bytes).await {
                    Ok(result) => Ok(result),
                    Err(_) => self.compress_none(content_bytes).await,
                },
            },
            _ => self.compress_none(content_bytes).await,
        }
    }

    async fn bytes_to_string_helper(&self, content_bytes: &[u8]) -> Result<String, ()> {
        match String::from_utf8(content_bytes.to_vec()) {
            Ok(contents) => Ok(contents),
            Err(e) => {
                let _error = e.utf8_error();
                Err(())
            }
        }
    }

    async fn decompress_none(&self, content_bytes: &[u8]) -> Result<Vec<u8>, ()> {
        Ok(content_bytes.to_vec())
    }

    async fn decompress_gzip(&self, content_bytes: &[u8]) -> Result<Vec<u8>, ()> {
        let mut decoder = flate2::read::GzDecoder::new(content_bytes);
        let mut contents = Vec::new();
        match decoder.read_to_end(&mut contents) {
            Ok(_) => Ok(contents),
            Err(_error) => Err(()),
        }
    }

    async fn decompress_brotli(&self, content_bytes: &[u8]) -> Result<Vec<u8>, ()> {
        let mut decoder = brotli::Decompressor::new(content_bytes, 4096);
        let mut contents = Vec::new();
        match decoder.read_to_end(&mut contents) {
            Ok(_) => Ok(contents),
            Err(_error) => Err(()),
        }
    }

    async fn decompress_zstd(&self, content_bytes: &[u8]) -> Result<Vec<u8>, ()> {
        match zstd::decode_all(content_bytes) {
            Ok(contents) => Ok(contents),
            Err(_error) => Err(()),
        }
    }

    fn looks_gzip(content_bytes: &[u8]) -> bool {
        content_bytes.len() >= 2 && content_bytes[0] == 0x1f && content_bytes[1] == 0x8b
    }

    fn looks_zstd(content_bytes: &[u8]) -> bool {
        content_bytes.len() >= 4
            && content_bytes[0] == 0x28
            && content_bytes[1] == 0xB5
            && content_bytes[2] == 0x2F
            && content_bytes[3] == 0xFD
    }

    async fn decompress(
        &self,
        content_bytes: &[u8],
        content_encoding: &str,
    ) -> (Result<Vec<u8>, ()>, String) {
        let encoding = content_encoding
            .split(',')
            .next()
            .unwrap_or(content_encoding)
            .trim()
            .to_ascii_lowercase();
        match encoding.as_str() {
            "gzip" | "x-gzip" => match self.decompress_gzip(content_bytes).await {
                Ok(result) => (Ok(result), String::from("gzip")),
                Err(_) => (Err(()), String::from("gzip")),
            },
            "br" | "brotli" => match self.decompress_brotli(content_bytes).await {
                Ok(result) => (Ok(result), String::from("br")),
                Err(_) => match self.decompress_gzip(content_bytes).await {
                    Ok(result) => (Ok(result), String::from("gzip")),
                    Err(_) => (Err(()), String::from("br")),
                },
            },
            "zstd" => match self.decompress_zstd(content_bytes).await {
                Ok(result) => (Ok(result), String::from("zstd")),
                Err(_) => (Err(()), String::from("zstd")),
            },
            _ => {
                if Self::looks_gzip(content_bytes) {
                    match self.decompress_gzip(content_bytes).await {
                        Ok(result) => (Ok(result), String::from("gzip")),
                        Err(_) => (
                            self.decompress_none(content_bytes).await,
                            String::from("identity"),
                        ),
                    }
                } else if Self::looks_zstd(content_bytes) {
                    match self.decompress_zstd(content_bytes).await {
                        Ok(result) => (Ok(result), String::from("zstd")),
                        Err(_) => (
                            self.decompress_none(content_bytes).await,
                            String::from("identity"),
                        ),
                    }
                } else {
                    (
                        self.decompress_none(content_bytes).await,
                        String::from("identity"),
                    )
                }
            }
        }
    }

    fn import_configuration(
        config: &NetworkProxy,
        configuration_name: &str,
        configuration_kind: ContentConfigurationKind,
    ) -> Result<Vec<ContentConfiguration>, ProductOSError> {
        let mut configuration_path = match config.configuration_path.to_owned() {
            Some(path) => path,
            None => String::from("./conf/"),
        };

        configuration_path = match configuration_path.strip_suffix("/") {
            None => configuration_path,
            Some(stripped) => stripped.to_string(),
        };

        configuration_path.push('/');
        configuration_path.push_str(
            configuration_name
                .strip_prefix("/")
                .unwrap_or(configuration_name),
        );
        configuration_path.push_str(".json");

        match fs::read_to_string(configuration_path.as_str()) {
            Ok(configuration) => match configuration_kind {
                ContentConfigurationKind::Replacer => {
                    match serde_json::from_str::<Vec<NetworkProxyContentReplacers>>(
                        configuration.as_str(),
                    ) {
                        Ok(conf) => {
                            let mut content_configuration = vec![];
                            for c in conf {
                                content_configuration.push(ContentConfiguration::Replacer(c))
                            }
                            Ok(content_configuration)
                        }
                        Err(e) => Err(ProductOSError::GenericError(format!(
                            "Unable to import configuration: {:?}",
                            e
                        ))),
                    }
                }
                ContentConfigurationKind::Injector => {
                    match serde_json::from_str::<Vec<NetworkProxyContentInjectors>>(
                        configuration.as_str(),
                    ) {
                        Ok(conf) => {
                            let mut content_configuration = vec![];
                            for c in conf {
                                content_configuration.push(ContentConfiguration::Injector(c))
                            }
                            Ok(content_configuration)
                        }
                        Err(e) => Err(ProductOSError::GenericError(format!(
                            "Unable to import configuration: {:?}",
                            e
                        ))),
                    }
                }
            },
            Err(e) => Err(ProductOSError::GenericError(format!(
                "Unable to import configuration: {:?}",
                e
            ))),
        }
    }
}

impl ProductOSMiddleware for BrowserProxyMiddlewareHandler {}

#[async_trait]
impl ProductOSMiddlewareAsync for BrowserProxyMiddlewareHandler {
    async fn before(&self, request: Request<Body>) -> BeforeResult {
        let request_id =
            RandomGenerator::get_random_string_one_time(32, &mut None::<product_os_random::RNG>);

        let (mut request_parts, request_body_in) = request.into_parts();
        let mut method = Method::from_http_method(&request_parts.method);
        let mut headers = request_parts.headers.to_owned();
        // CONNECT and WebSocket upgrade requests do not carry an application body. Waiting for
        // their HTTP/2 stream to finish is both unnecessary and unsafe: browsers are allowed to
        // cancel it as the upgrade completes. Keep their URI/header rewrite path, but never
        // buffer the transport stream.
        let transport_handshake =
            method == Method::CONNECT || is_websocket_upgrade_request(&headers);
        let mut request_body: Vec<u8> = if transport_handshake {
            Vec::new()
        } else {
            match request_body_in.convert_to_bytes().await {
                Ok(bytes) => bytes.to_vec(),
                Err(_err) => {
                    // Do not forward a cancelled write as an empty form/JSON request: that could
                    // make a partially cancelled externally visible action succeed differently.
                    let mut cancellation_response = Response::new(Body::empty());
                    *cancellation_response.status_mut() =
                        StatusCode::from_u16(499).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
                    return BeforeResult::Bypass(cancellation_response);
                }
            }
        };

        // Reconstruct request Url
        let host_header = headers.get("host").and_then(|value| value.to_str().ok());
        let request_uri_string = match ensure_request_uri_has_scheme(
            &request_parts.uri,
            request_parts.uri.to_string().as_str(),
            host_header,
        ) {
            Some(uri) => uri,
            None => {
                return BeforeResult::Result(Request::from_parts(
                    request_parts,
                    Body::from(request_body),
                ));
            }
        };

        /*
        if request_uri_string.contains("#") {
            let hash_replace = Regex::new("#.*").unwrap();
            request_uri_string = hash_replace.replace(request_uri_string.as_str(), "#").to_string();
        }
        else {
            request_uri_string.push_str("#");
        }
        request_uri_string.push_str(request_id.as_str());
        */
        let request_uri = match Uri::from_str(request_uri_string.as_str()) {
            Ok(uri) => uri,
            Err(_err) => {
                return BeforeResult::Result(Request::from_parts(
                    request_parts,
                    Body::from(request_body),
                ));
            }
        };
        let host = match request_uri.host() {
            None => "unknown",
            Some(h) => h,
        };

        let path = request_uri.path();
        let path_split = path.split("/").collect::<Vec<&str>>();
        let filename = if path_split.len() > 1 {
            path_split.last().unwrap()
        } else {
            ""
        };

        if let Some(window_id) = self.local_file_registry.window_id(host) {
            if let Ok(value) = HeaderValue::from_str(window_id.as_str()) {
                headers.insert(HeaderName::from_str("WindowID").unwrap(), value);
            }
        }

        let browser_id = resolve_outbound_window_id(
            &self.navigation_registry,
            &headers,
            request_uri_string.as_str(),
        );

        let uri_hash = canonical_proxy_uri_hash(&request_uri, browser_id.as_str());
        let mut modified_request_uri_string =
            canonical_proxy_uri_string(&request_uri, browser_id.as_str());
        let is_bootstrap_document = self.bootstrap_host_registry.contains(host)
            && method != Method::CONNECT
            && method == Method::GET
            && is_bootstrap_shell_path(path)
            && !is_websocket_upgrade_request(&headers)
            && match headers.get("sec-fetch-dest") {
                None => true,
                Some(value) => value
                    .to_str()
                    .map(|dest| dest == "document")
                    .unwrap_or(false),
            };

        let is_bootstrap_favicon = self.bootstrap_host_registry.contains(host)
            && method == Method::GET
            && path == "/favicon.ico";

        // Track new requests, so long as the request is not a CONNECT (usually associated with establishing SSL)
        let mut response_tracker_group = String::from("response_tracker:");
        response_tracker_group.push_str(browser_id.as_str());

        match self
            .key_value_store
            .group_specific_get(uri_hash.as_str(), response_tracker_group.as_str())
        {
            Ok(count_string) => {
                let count = count_string.parse::<u64>().unwrap_or(0);
                if self
                    .key_value_store
                    .group_specific_set(
                        uri_hash.as_str(),
                        (count + 1).to_string().as_str(),
                        response_tracker_group.as_str(),
                    )
                    .is_ok()
                {};
            }
            Err(_) => {
                if self
                    .key_value_store
                    .group_specific_set(
                        uri_hash.as_str(),
                        1.to_string().as_str(),
                        response_tracker_group.as_str(),
                    )
                    .is_ok()
                {};
            }
        }

        // Apply helpers to response (release lock before script injection on bypass HTML).
        let helper_bypass = match self.helpers.try_lock_for(Duration::from_secs(10)) {
            None => None,
            Some(helpers) => {
                let mut bypass_result = None;
                for helper in helpers.iter() {
                    if let Ok(check_bypass) = helper
                        .bypass_request(
                            &mut modified_request_uri_string,
                            &mut method,
                            &mut headers,
                            &mut request_body,
                        )
                        .await
                    {
                        if let Some(bypass) = check_bypass {
                            bypass_result = Some(bypass);
                            break;
                        }
                    }
                }
                bypass_result
            }
        };
        if let Some(bypass) = helper_bypass {
            if method == Method::POST {
                return bypass;
            }
            return self
                .inject_automation_scripts_into_bypass(bypass, &method, &headers, &request_uri)
                .await;
        }

        // Apply helpers to request (including CONNECT / HTTP/2 WebSocket — alter_request
        // must run before the CONNECT branch so masked wss:// URLs rewrite to localhost).
        match self.helpers.try_lock_for(Duration::from_secs(10)) {
            None => {}
            Some(helpers) => {
                for helper in helpers.iter() {
                    let before = modified_request_uri_string.clone();
                    if helper
                        .alter_request(
                            &mut modified_request_uri_string,
                            &mut method,
                            &mut headers,
                            &mut request_body,
                        )
                        .await
                        .is_ok()
                    {}
                    if modified_request_uri_string != before
                        && modified_request_uri_string.contains("localhost:")
                    {
                        break;
                    }
                }
            }
        }

        match Method::from_http_method(&method.to_http_method()) {
            // HTTPS tunnel or HTTP/2 WebSocket CONNECT — apply altered URI below, do not return early.
            Method::CONNECT => {}
            _ => {
                if crate::local_file_registry::is_local_file_host(host) {
                    return self
                        .serve_local_file(host, path, &method, &headers, &request_uri)
                        .await;
                }

                // MITM-forged bootstrap shell (document only). Script and socket paths
                // are served by helper bypass_request / alter_request above.
                if is_bootstrap_favicon {
                    return BeforeResult::Bypass(
                        Response::builder()
                            .status(StatusCode::NO_CONTENT)
                            .body(Body::empty())
                            .unwrap(),
                    );
                }
                if is_bootstrap_document {
                    return self
                        .serve_bootstrap_page(host, &method, &headers, &request_uri)
                        .await;
                }

                // If the content has been cached, return the cached version
                match self.proxy_cache.get_cached(&request_uri, uri_hash) {
                    None => {}
                    Some(cached_response) => {
                        let mut response = Response::builder().status(StatusCode::OK);

                        for (name, value) in &cached_response.headers {
                            response = response.header(name.as_str(), value.as_str());
                        }

                        return BeforeResult::Bypass(
                            response
                                .body(BodyBytes::from(product_os_request::Full::new(Bytes::from(
                                    cached_response.content.to_vec(),
                                ))))
                                .unwrap(),
                        );
                    }
                }

                // Block any unwanted urls and return an empty response
                if self.config.block_urls && self.url_filter.find(host).is_some() {
                    return BeforeResult::Bypass(Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/html")
                        .body(Body::from("<html><head><title></title><!--Proxy empty response--></head><body></body></html>"))
                        .unwrap());
                }

                // Block any unwanted extensions and return an empty response
                if self.config.block_extensions && self.extension_filter.find(filename).is_some() {
                    return BeforeResult::Bypass(Response::builder()
                        .status(StatusCode::OK)
                        .header("content-type", "text/html")
                        .body(Body::from("<html><head><title></title><!--Proxy empty response--></head><body></body></html>"))
                        .unwrap());
                }

                if self.config.enable_content_type_matchers {
                    // Check by content type whether to continue
                    match headers.get("content-type") {
                        None => {}
                        Some(content_type) => {
                            // If no match then filter out
                            if self
                                .content_matcher
                                .find(content_type.to_str().unwrap())
                                .is_none()
                            {
                                return BeforeResult::Bypass(Response::builder()
                                    .status(StatusCode::OK)
                                    .header("content-type", "text/html")
                                    .body(Body::from("<html><head><title></title><!--Proxy empty response--></head><body></body></html>"))
                                    .unwrap());
                            }
                        }
                    }

                    // Block non-matching host page redirects
                    /*
                    if (url.getHost != urlChainTracker(windowID).last.getHost && contentType != null && (resourceMatcher findFirstIn contentType).isEmpty) {
                        Logger.trace(s"Returning empty response for unwanted content based on non-matching host and resource ${url.toString}", Logger.HYPER_VERBOSE_INTENSITY)
                        return emptyHttpResponse.copy
                    }
                    */
                }

                if self.config.enable_content_type_filters {
                    // Check by content type whether to continue
                    match headers.get("content-type") {
                        None => {}
                        Some(content_type) => {
                            // If match then filter out
                            if self
                                .content_filter
                                .find(content_type.to_str().unwrap())
                                .is_some()
                            {
                                return BeforeResult::Bypass(Response::builder()
                                    .status(StatusCode::OK)
                                    .header("content-type", "text/html")
                                    .body(Body::from("<html><head><title></title><!--Proxy empty response--></head><body></body></html>"))
                                    .unwrap());
                            }
                        }
                    }

                    // Block non-matching host page redirects
                    /*
                    if (url.getHost != urlChainTracker(windowID).last.getHost && contentType != null && (resourceMatcher findFirstIn contentType).isEmpty) {
                        Logger.trace(s"Returning empty response for unwanted content based on non-matching host and resource ${url.toString}", Logger.HYPER_VERBOSE_INTENSITY)
                        return emptyHttpResponse.copy
                    }
                    */
                }

                if self.config.enable_domain_filter {
                    // Block anything where the host data does not match
                    let url_chain_tracker_group = String::from("url_chain_tracker");

                    if let Ok(url_chain_string) = self
                        .key_value_store
                        .group_specific_get(browser_id.as_str(), url_chain_tracker_group.as_str())
                    {
                        let url_chain: Vec<String> =
                            match serde_json::from_str(url_chain_string.as_str()) {
                                Ok(chain) => chain,
                                Err(_) => vec![],
                            };
                        let chain_host = url_chain
                            .last()
                            .and_then(|u| Uri::from_str(u).ok())
                            .and_then(|u| u.host().map(|h| h.to_string()));
                        if let Some(chain_host) = chain_host {
                            if host != chain_host.as_str() {
                                return BeforeResult::Bypass(Response::builder()
                                    .status(StatusCode::OK)
                                    .header("content-type", "text/html")
                                    .body(Body::from("<html><head><title></title><!--Proxy empty response--></head><body></body></html>"))
                                    .unwrap());
                            }
                        }
                    }
                }
            }
        }
        match Uri::from_str(modified_request_uri_string.as_str()) {
            Ok(uri) => {
                request_parts.uri = uri;
            }
            Err(_e) => {}
        };

        request_parts.method = method.to_http_method();
        request_parts.headers = headers;

        let modified_request_headers = &mut request_parts.headers;

        let mut headers_remove = vec![];
        for (original_header_name, original_header_value) in modified_request_headers.iter_mut() {
            let _action_remove = false;
            let mut header_name = original_header_name.to_owned();
            let mut header_value = original_header_value.to_owned();
            let name = original_header_name.as_str().to_string();
            let value = match original_header_value.to_str() {
                Ok(value) => value.to_string(),
                Err(_) => String::new(),
            };

            for replacer_matcher in self.request_header_manipulator_matchers.iter() {
                let matcher = replacer_matcher.1.clone();
                let kind = matcher.0.as_str();
                let header_matcher = matcher.1;
                let header_action = matcher.2;
                let name_replace = matcher.3;
                let value_replace = matcher.4;
                let value_match = matcher.5;

                if kind == "name" && header_matcher.find(name.as_str()).is_some() {
                    match header_action {
                        NetworkProxyManipulatorAction::Update
                        | NetworkProxyManipulatorAction::Upsert => {
                            header_name = match name_replace {
                                Some(name) => match HeaderName::from_bytes(name.as_bytes()) {
                                    Ok(hn) => hn,
                                    Err(_e) => HeaderName::from_static("invalid"),
                                },
                                None => header_name,
                            };

                            header_value = match value_replace {
                                Some(mut value_replace) => {
                                    match value_match {
                                        None => {}
                                        Some(matcher) => {
                                            let regex = Regex::new(matcher.as_str()).unwrap();
                                            value_replace = regex
                                                .replace_all(value.as_str(), value_replace.as_str())
                                                .to_string();
                                        }
                                    }

                                    match HeaderValue::from_bytes(value_replace.as_bytes()) {
                                        Ok(hv) => hv,
                                        Err(_e) => HeaderValue::from_static("invalid"),
                                    }
                                }
                                None => header_value,
                            };
                        }
                        NetworkProxyManipulatorAction::Remove => {
                            headers_remove.push(header_name.to_owned());
                        }
                        NetworkProxyManipulatorAction::Insert => {}
                    }
                } else if kind == "value" && header_matcher.find(value.as_str()).is_some() {
                    match header_action {
                        NetworkProxyManipulatorAction::Update
                        | NetworkProxyManipulatorAction::Upsert => {
                            header_name = match name_replace {
                                Some(name) => match HeaderName::from_bytes(name.as_bytes()) {
                                    Ok(hn) => hn,
                                    Err(_e) => HeaderName::from_static("invalid"),
                                },
                                None => header_name,
                            };

                            header_value = match value_replace {
                                Some(mut value_replace) => {
                                    match value_match {
                                        None => {}
                                        Some(matcher) => {
                                            let regex = Regex::new(matcher.as_str()).unwrap();
                                            value_replace = regex
                                                .replace_all(value.as_str(), value_replace.as_str())
                                                .to_string();
                                        }
                                    }

                                    match HeaderValue::from_bytes(value_replace.as_bytes()) {
                                        Ok(hv) => hv,
                                        Err(_e) => HeaderValue::from_static("invalid"),
                                    }
                                }
                                None => header_value,
                            };
                        }
                        NetworkProxyManipulatorAction::Remove => {
                            headers_remove.push(header_name.to_owned());
                        }
                        NetworkProxyManipulatorAction::Insert => {}
                    }
                }
            }
        }

        for header_name in headers_remove {
            modified_request_headers.remove(header_name);
        }

        for replacer_matcher in self.request_header_manipulator_matchers.iter() {
            let matcher = replacer_matcher.1.clone();
            let _kind = matcher.0.as_str();
            let _header_matcher = matcher.1;
            let header_action = matcher.2;
            let name_replace = matcher.3;
            let value_replace = matcher.4;
            let _value_match = matcher.5;

            let header_name = match name_replace {
                Some(name) => name,
                None => String::new(),
            };
            let header_value = match value_replace {
                Some(value) => value,
                None => String::new(),
            };

            match header_action {
                NetworkProxyManipulatorAction::Update => {}
                NetworkProxyManipulatorAction::Remove => {}
                NetworkProxyManipulatorAction::Insert => {
                    if let Ok(name) = HeaderName::from_str(header_name.as_str()) {
                        if let Ok(value) = HeaderValue::from_str(header_value.as_str()) {
                            modified_request_headers.insert(name, value);
                        };
                    }
                }
                NetworkProxyManipulatorAction::Upsert => {
                    if !modified_request_headers.contains_key(header_name.to_owned()) {
                        if let Ok(name) = HeaderName::from_str(header_name.as_str()) {
                            if let Ok(value) = HeaderValue::from_str(header_value.as_str()) {
                                modified_request_headers.insert(name, value);
                            };
                        }
                    }
                }
            }
        }

        // Do this after configured header mutations so the upstream response is
        // always safe for the proxy's HTML/script transformation pipeline.
        force_identity_upstream_encoding(modified_request_headers);

        modified_request_headers.insert(
            HeaderName::from_str("WindowID").unwrap(),
            HeaderValue::from_str(browser_id.as_str()).unwrap(),
        );
        modified_request_headers.insert(
            HeaderName::from_str("RequestID").unwrap(),
            HeaderValue::from_str(request_id.as_str()).unwrap(),
        );

        // Track URL - request
        let url_last_visit_tracker_group = String::from("url_last_visit_tracker");

        let _ = self.key_value_store.group_specific_set(
            modified_request_uri_string.as_str(),
            serde_json::to_string(&Utc::now().timestamp())
                .unwrap()
                .as_str(),
            url_last_visit_tracker_group.as_str(),
        );
        if self.network_observer.is_some() && browser_id != UNKNOWN_BROWSER {
            // RequestID is assigned before the upstream request and survives redirects.  URL-only
            // keys caused duplicate concurrent requests to steal each other's response traces.
            let key = format!("{}|{}", browser_id, request_id);
            let headers = request_parts
                .headers
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or_default().to_string()))
                .collect();
            self.pending_network_requests
                .lock()
                .entry(key)
                .or_default()
                .push(PendingNetworkRequest {
                    browser_id: browser_id.to_string(),
                    method: format!("{:?}", method),
                    headers,
                    body: request_body.clone(),
                    started_at_ms: SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|duration| duration.as_millis())
                        .unwrap_or_default(),
                    started_at: Instant::now(),
                });
        }
        let modified_request = Request::from_parts(request_parts, Body::from(request_body));

        BeforeResult::Result(modified_request)
    }

    async fn after(&self, response: Response<Body>, request_data: RequestData) -> Response<Body> {
        let mut status = response.status();
        // let status_code = status.as_u16();

        let mut headers = response.headers().clone();
        let _response_code = response.status();

        // Reconstruct response Url
        let response_uri = request_data.uri.to_owned();
        let browser_id = resolve_outbound_window_id(
            &self.navigation_registry,
            &request_data.headers,
            response_uri.to_string().as_str(),
        );
        let _uri_string = canonical_proxy_uri_string(&response_uri, browser_id.as_str());
        let uri_hash = canonical_proxy_uri_hash(&response_uri, browser_id.as_str());
        /*
        let body_bytes_data = match response.data().await {
            Some(result) => {
                match result {
                    Ok(bytes) => bytes.to_ascii_lowercase(),
                    Err(_) => Vec::new()
                }
            }
            None => Vec::new()
        };
        */

        let mut bytes_response = BodyBytes::from(response);
        let mut body_bytes = match bytes_response.as_bytes().await {
            Ok(bytes) => bytes.to_vec(),
            Err(_) => Vec::new(),
        };

        let query = response_uri.query().unwrap_or_default();
        let _query_parts = query_string_to_object(query.to_string(), false, false);

        let browser_id = match request_data.headers.get("WindowID") {
            None => "unknown_browser",
            Some(v) => v.to_str().unwrap_or("unknown_browser"),
        }
        .to_string();

        let _request_id = match request_data.headers.get("RequestID") {
            None => "unknown_browser",
            Some(v) => v.to_str().unwrap_or("unknown_browser"),
        }
        .to_string();

        let request_uri_string = response_uri.to_string();
        propagate_window_id_on_redirect(
            &status,
            &mut headers,
            &request_data.headers,
            request_uri_string.as_str(),
        );
        let url_status_tracker_group = String::from("url_status_tracker");

        let _ = self.key_value_store.group_specific_set(
            response_uri.to_string().as_str(),
            serde_json::to_string(&status.as_u16()).unwrap().as_str(),
            url_status_tracker_group.as_str(),
        );

        // Track URL - request
        let url_last_visit_tracker_group = String::from("url_last_visit_tracker");

        let _ = self.key_value_store.group_specific_set(
            response_uri.to_string().as_str(),
            serde_json::to_string(&Utc::now().timestamp())
                .unwrap()
                .as_str(),
            url_last_visit_tracker_group.as_str(),
        );

        let mut response_tracker_group = String::from("response_tracker:");
        response_tracker_group.push_str(browser_id.as_str());

        match self
            .key_value_store
            .group_specific_get(uri_hash.as_str(), response_tracker_group.as_str())
        {
            Ok(_current_count) => {
                let content_type_string = match headers.get("content-type") {
                    None => "unknown_type/unknown_type",
                    Some(ct) => ct.to_str().unwrap(),
                }
                .to_owned();

                let content_encoding_string = match headers.get("content-encoding") {
                    None => "unknown",
                    Some(ct) => ct.to_str().unwrap(),
                }
                .to_owned();

                let _content_type = content_type_string.as_str();

                match self
                    .decompress(&body_bytes, content_encoding_string.as_str())
                    .await
                {
                    (Ok(decompressed), content_compression) => {
                        let mut processed = decompressed;

                        match self.bytes_to_string_helper(&processed).await {
                            Ok(mut contents) => {
                                if self
                                    .content_matcher
                                    .find(content_type_string.as_str())
                                    .is_some()
                                {
                                    for replacer_matcher in self.content_replacer_matchers.iter() {
                                        let matcher = replacer_matcher.1.clone();
                                        let content_type_matcher = matcher.0;
                                        let find = matcher.1;
                                        let replace = matcher.2;
                                        let limit = matcher.3;

                                        if content_type_matcher
                                            .find(content_type_string.as_str())
                                            .is_some()
                                        {
                                            match find.replacen(
                                                contents.as_str(),
                                                limit,
                                                replace.as_str(),
                                            ) {
                                                std::borrow::Cow::Borrowed(_) => {}
                                                std::borrow::Cow::Owned(modified_content) => {
                                                    contents = modified_content;
                                                }
                                            }
                                        }
                                    }

                                    for injector_matcher in self.content_injector_matchers.iter() {
                                        let matcher = injector_matcher.1.clone();
                                        let find = matcher.0;
                                        let inject = matcher.1;
                                        let data = matcher.2;

                                        let replace = match inject.as_str() {
                                            "before" => {
                                                let mut replacer = data.clone();
                                                replacer.push_str(find.as_str());
                                                replacer
                                            }
                                            "after" => {
                                                let mut replacer = find.clone();
                                                replacer.push_str(data.as_str());
                                                replacer
                                            }
                                            "replace" => data,
                                            _ => String::new(),
                                        };
                                        let modified_content =
                                            contents.replace(find.as_str(), replace.as_str());
                                        contents = modified_content;
                                    }
                                }

                                // Apply helpers to response
                                match self.helpers.try_lock_for(Duration::from_secs(10)) {
                                    None => {}
                                    Some(helpers) => {
                                        for helper in helpers.iter() {
                                            if let Ok(_) = helper
                                                .alter_text_response(
                                                    &mut status,
                                                    &mut headers,
                                                    &mut contents,
                                                    &request_data,
                                                )
                                                .await
                                            {}
                                        }
                                    }
                                }

                                processed = contents.into_bytes();
                            }
                            Err(_) => {
                                // Keep decompressed bytes; do not fall back to the compressed body.
                            }
                        }

                        // Apply helpers to response
                        match self.helpers.try_lock_for(Duration::from_secs(10)) {
                            None => {}
                            Some(helpers) => {
                                for helper in helpers.iter() {
                                    if let Ok(_) = helper
                                        .alter_raw_response(
                                            &mut status,
                                            &mut headers,
                                            &mut processed,
                                            &request_data,
                                        )
                                        .await
                                    {}
                                }
                            }
                        }

                        body_bytes = processed;

                        headers.remove("content-encoding");

                        match content_compression.as_str() {
                            "gzip" => {
                                if let Ok(value) = HeaderValue::from_str("gzip") {
                                    headers.insert("content-encoding", value);
                                }
                            }
                            "br" => {
                                if let Ok(value) = HeaderValue::from_str("br") {
                                    headers.insert("content-encoding", value);
                                }
                            }
                            "zstd" => {
                                if let Ok(value) = HeaderValue::from_str("zstd") {
                                    headers.insert("content-encoding", value);
                                }
                            }
                            _ => if let Ok(_value) = HeaderValue::from_str("identity") {},
                        }

                        let uncompressed = body_bytes.clone();
                        body_bytes = match self
                            .compress(&body_bytes, content_compression.as_str())
                            .await
                        {
                            Ok(compressed) => compressed,
                            Err(_) => {
                                headers.remove("content-encoding");
                                uncompressed
                            }
                        };
                    }
                    (Err(_), _encoding) => {}
                }

                // Capture after all response helpers have run so network records describe the
                // payload and status actually delivered to the page (including interdiction).
                if let Some(observer) = &self.network_observer {
                    let key = format!("{}|{}", browser_id, _request_id);
                    if let Some(pending) = self
                        .pending_network_requests
                        .lock()
                        .get_mut(&key)
                        .and_then(|requests| requests.pop())
                    {
                        let response_headers = headers
                            .iter()
                            .map(|(k, v)| {
                                (k.to_string(), v.to_str().unwrap_or_default().to_string())
                            })
                            .collect();
                        let redirect_url = if status.is_redirection() {
                            headers
                                .get("location")
                                .and_then(|value| value.to_str().ok())
                                .map(str::to_owned)
                        } else {
                            None
                        };
                        observer.record_http_with_metadata(
                            &pending.browser_id,
                            &pending.method,
                            response_uri.to_string().as_str(),
                            pending.headers,
                            pending.body,
                            status.as_u16(),
                            response_headers,
                            body_bytes.clone(),
                            crate::HttpTraceMetadata {
                                request_id: _request_id.clone(),
                                started_at_ms: pending.started_at_ms,
                                duration_ms: pending
                                    .started_at
                                    .elapsed()
                                    .as_millis()
                                    .try_into()
                                    .unwrap_or(u64::MAX),
                                redirect_url,
                            },
                        );
                    }
                }

                let mut headers_map = HashMap::new();
                for (key, value) in &headers {
                    if let Ok(value) = value.to_str() {
                        headers_map.insert(key.as_str().to_string(), value.to_string());
                    }
                }

                if self.proxy_cache.cache_content(
                    response_uri.to_owned(),
                    uri_hash.to_owned(),
                    headers_map,
                    body_bytes.to_owned(),
                ) {};
                if self
                    .key_value_store
                    .group_specific_remove(uri_hash.as_str(), response_tracker_group.as_str())
                    .is_ok()
                {};
                //headers.insert(HeaderName::from_str("Keep-Alive").unwrap(), HeaderValue::from(5000));
            }
            Err(_) => {
                // ();
            }
        }

        let mut response_to_return = Response::builder();

        headers.remove("content-length");
        headers.insert("content-length", HeaderValue::from(body_bytes.len()));

        let response_body = BodyBytes::from(product_os_request::Full::new(Bytes::from(body_bytes)));

        let mut csp_directives_named = vec![];

        for (original_header_name, original_header_value) in &headers {
            let mut action_remove = false;
            let mut header_name = original_header_name.to_owned();
            let mut header_value = original_header_value.to_owned();
            let name = original_header_name.as_str().to_string();
            let value = match original_header_value.to_str() {
                Ok(value) => value.to_string(),
                Err(_) => String::new(),
            };

            if name.as_str() == "content-security-policy" {
                let csp_directives_split = value.split(";");
                let mut csp_directives = vec![];
                for directive in csp_directives_split {
                    let trimmed = directive.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    csp_directives.push(trimmed.to_string());
                }

                for directive in &mut csp_directives {
                    let directive_parts = directive.trim().splitn(2, " ").collect::<Vec<&str>>();

                    match directive_parts.first() {
                        None => {}
                        Some(directive_name) => {
                            csp_directives_named.push(directive_name.trim().to_string());

                            match directive_parts.get(1) {
                                None => {
                                    if directive_name
                                        .trim()
                                        .eq_ignore_ascii_case("upgrade-insecure-requests")
                                    {
                                    } else {
                                    }
                                }
                                Some(directive_value) => {
                                    let mut directive_name = directive_name.trim().to_string();
                                    let mut directive_value = directive_value.trim().to_string();

                                    for replacer_matcher in
                                        self.content_security_policy_manipulator_matchers.iter()
                                    {
                                        let matcher = replacer_matcher.1.clone();
                                        let kind = matcher.0.as_str();
                                        let csp_matcher = matcher.1;
                                        let csp_action = matcher.2;
                                        let name_replace = matcher.3;
                                        let value_replace = matcher.4;
                                        let value_match = matcher.5;

                                        if kind == "name"
                                            && csp_matcher.find(name.as_str()).is_some()
                                        {
                                            match csp_action {
                                                NetworkProxyManipulatorAction::Update
                                                | NetworkProxyManipulatorAction::Upsert => {
                                                    directive_name = match name_replace {
                                                        Some(name) => name,
                                                        None => directive_name,
                                                    };

                                                    directive_value = match value_replace {
                                                        Some(mut value_replace) => {
                                                            match value_match {
                                                                None => {}
                                                                Some(matcher) => {
                                                                    let regex = Regex::new(
                                                                        matcher.as_str(),
                                                                    )
                                                                    .unwrap();
                                                                    value_replace = regex
                                                                        .replace_all(
                                                                            value.as_str(),
                                                                            value_replace.as_str(),
                                                                        )
                                                                        .to_string();
                                                                }
                                                            }

                                                            value_replace
                                                        }
                                                        None => directive_value,
                                                    };
                                                }
                                                NetworkProxyManipulatorAction::Remove => {
                                                    action_remove = true;
                                                }
                                                NetworkProxyManipulatorAction::Insert => {}
                                            }
                                        } else if kind == "value"
                                            && csp_matcher.find(value.as_str()).is_some()
                                        {
                                            match csp_action {
                                                NetworkProxyManipulatorAction::Update
                                                | NetworkProxyManipulatorAction::Upsert => {
                                                    directive_name = match name_replace {
                                                        Some(name) => name,
                                                        None => directive_name,
                                                    };

                                                    directive_value = match value_replace {
                                                        Some(mut value_replace) => {
                                                            match value_match {
                                                                None => {}
                                                                Some(matcher) => {
                                                                    let regex = Regex::new(
                                                                        matcher.as_str(),
                                                                    )
                                                                    .unwrap();
                                                                    value_replace = regex
                                                                        .replace_all(
                                                                            value.as_str(),
                                                                            value_replace.as_str(),
                                                                        )
                                                                        .to_string();
                                                                }
                                                            }

                                                            value_replace
                                                        }
                                                        None => directive_value,
                                                    };
                                                }
                                                NetworkProxyManipulatorAction::Remove => {
                                                    action_remove = true;
                                                }
                                                NetworkProxyManipulatorAction::Insert => {}
                                            }
                                        }
                                    }

                                    *directive = format!("{directive_name} {directive_value}");
                                }
                            }
                        }
                    }
                }

                for replacer_matcher in self.content_security_policy_manipulator_matchers.iter() {
                    let matcher = replacer_matcher.1.clone();
                    let _kind = matcher.0.as_str();
                    let _csp_matcher = matcher.1;
                    let csp_action = matcher.2;
                    let name_replace = matcher.3;
                    let value_replace = matcher.4;
                    let _value_match = matcher.5;

                    let directive_name = match name_replace {
                        Some(name) => name,
                        None => String::new(),
                    };
                    let directive_value = match value_replace {
                        Some(value) => value,
                        None => String::new(),
                    };

                    let directive = format!("{directive_name} {directive_value}");

                    match csp_action {
                        NetworkProxyManipulatorAction::Update => {}
                        NetworkProxyManipulatorAction::Remove => {}
                        NetworkProxyManipulatorAction::Insert => {
                            match response_to_return.headers_mut() {
                                None => {}
                                Some(headers) => {
                                    if let Ok(name) =
                                        HeaderName::from_str("content-security-policy")
                                    {
                                        if let Ok(value) = HeaderValue::from_str(directive.as_str())
                                        {
                                            headers.insert(name, value);
                                        };
                                    }
                                }
                            }
                        }
                        NetworkProxyManipulatorAction::Upsert => {
                            if !csp_directives_named.contains(&directive_name) {
                                match response_to_return.headers_mut() {
                                    None => {}
                                    Some(headers) => {
                                        if let Ok(name) =
                                            HeaderName::from_str("content-security-policy")
                                        {
                                            if let Ok(value) =
                                                HeaderValue::from_str(directive.as_str())
                                            {
                                                headers.insert(name, value);
                                            };
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                let updated_csp_string = csp_directives.join(";");

                match HeaderValue::from_str(updated_csp_string.as_str()) {
                    Ok(new_value) => {
                        header_value = new_value;
                    }
                    Err(_e) => {}
                }
            }

            for replacer_matcher in self.response_header_manipulator_matchers.iter() {
                let matcher = replacer_matcher.1.clone();
                let kind = matcher.0.as_str();
                let header_matcher = matcher.1;
                let header_action = matcher.2;
                let name_replace = matcher.3;
                let value_replace = matcher.4;
                let value_match = matcher.5;

                if kind == "name" && header_matcher.find(name.as_str()).is_some() {
                    match header_action {
                        NetworkProxyManipulatorAction::Update
                        | NetworkProxyManipulatorAction::Upsert => {
                            header_name = match name_replace {
                                Some(name) => match HeaderName::from_bytes(name.as_bytes()) {
                                    Ok(hn) => hn,
                                    Err(_e) => HeaderName::from_static("invalid"),
                                },
                                None => header_name,
                            };

                            header_value = match value_replace {
                                Some(mut value_replace) => {
                                    match value_match {
                                        None => {}
                                        Some(matcher) => {
                                            let regex = Regex::new(matcher.as_str()).unwrap();
                                            value_replace = regex
                                                .replace_all(value.as_str(), value_replace.as_str())
                                                .to_string();
                                        }
                                    }

                                    match HeaderValue::from_bytes(value_replace.as_bytes()) {
                                        Ok(hv) => hv,
                                        Err(_e) => HeaderValue::from_static("invalid"),
                                    }
                                }
                                None => header_value,
                            };
                        }
                        NetworkProxyManipulatorAction::Remove => {
                            action_remove = true;
                        }
                        NetworkProxyManipulatorAction::Insert => {}
                    }
                } else if kind == "value" && header_matcher.find(value.as_str()).is_some() {
                    match header_action {
                        NetworkProxyManipulatorAction::Update
                        | NetworkProxyManipulatorAction::Upsert => {
                            header_name = match name_replace {
                                Some(name) => match HeaderName::from_bytes(name.as_bytes()) {
                                    Ok(hn) => hn,
                                    Err(_e) => HeaderName::from_static("invalid"),
                                },
                                None => header_name,
                            };

                            header_value = match value_replace {
                                Some(mut value_replace) => {
                                    match value_match {
                                        None => {}
                                        Some(matcher) => {
                                            let regex = Regex::new(matcher.as_str()).unwrap();
                                            value_replace = regex
                                                .replace_all(value.as_str(), value_replace.as_str())
                                                .to_string();
                                        }
                                    }

                                    match HeaderValue::from_bytes(value_replace.as_bytes()) {
                                        Ok(hv) => hv,
                                        Err(_e) => HeaderValue::from_static("invalid"),
                                    }
                                }
                                None => header_value,
                            };
                        }
                        NetworkProxyManipulatorAction::Remove => {
                            action_remove = true;
                        }
                        NetworkProxyManipulatorAction::Insert => {}
                    }
                }
            }

            if !action_remove {
                response_to_return = response_to_return.header(header_name, header_value);
            }
        }

        for replacer_matcher in self.response_header_manipulator_matchers.iter() {
            let filter = replacer_matcher.1.clone();
            let _kind = filter.0.as_str();
            let _header_matcher = filter.1;
            let header_action = filter.2;
            let name_replace = filter.3;
            let value_replace = filter.4;
            let _value_match = filter.5;

            let header_name = match name_replace {
                Some(name) => name,
                None => String::new(),
            };
            let header_value = match value_replace {
                Some(value) => value,
                None => String::new(),
            };

            match header_action {
                NetworkProxyManipulatorAction::Update => {}
                NetworkProxyManipulatorAction::Remove => {}
                NetworkProxyManipulatorAction::Insert => match response_to_return.headers_mut() {
                    None => {}
                    Some(headers) => {
                        if let Ok(name) = HeaderName::from_str(header_name.as_str()) {
                            if let Ok(value) = HeaderValue::from_str(header_value.as_str()) {
                                headers.insert(name, value);
                            };
                        }
                    }
                },
                NetworkProxyManipulatorAction::Upsert => match response_to_return.headers_mut() {
                    None => {}
                    Some(headers) => {
                        if !headers.contains_key(header_name.to_owned()) {
                            if let Ok(name) = HeaderName::from_str(header_name.as_str()) {
                                if let Ok(value) = HeaderValue::from_str(header_value.as_str()) {
                                    headers.insert(name, value);
                                };
                            }
                        }
                    }
                },
            }
        }

        // Set status
        response_to_return = response_to_return.status(status);
        match response_to_return.body(response_body) {
            Ok(response) => response,
            Err(_e) => Response::builder()
                .status(StatusCode::INTERNAL_SERVER_ERROR)
                .body(BodyBytes::empty())
                .unwrap(),
        }
    }

    async fn before_product_os_response(&self, request: Request<Body>) -> BeforeResult {
        self.before(request).await
    }

    async fn after_product_os_response(
        &self,
        response: ProductOSResponse<BodyBytes>,
        request_data: RequestData,
    ) -> Response<Body> {
        let status = response.try_status().unwrap_or(StatusCode::OK);
        let headers = response.try_get_headers().unwrap_or_default();

        let body_bytes = match self.requester.bytes(response).await {
            Ok(bytes) => bytes.to_vec(),
            Err(_) => Vec::new(),
        };
        let response_body = BodyBytes::from(Full::new(Bytes::from(body_bytes.clone())));

        let mut response = Response::builder().status(status);

        for (name, value) in headers {
            response = response.header(
                HeaderName::from_str(name.as_str()).unwrap(),
                HeaderValue::from_str(value.as_str()).unwrap(),
            );
        }

        match response.body(response_body) {
            Ok(response) => self.after(response, request_data).await,
            Err(e) => Response::builder()
                .status(StatusCode::INTERNAL_SERVER_ERROR)
                .body(Body::from(e.to_string()))
                .unwrap(),
        }
    }

    async fn success(
        &self,
        response: Response<Body>,
        _request_data: RequestData,
    ) -> Response<Body> {
        response
    }

    async fn failure(
        &self,
        response: Response<Body>,
        _request_data: RequestData,
    ) -> Response<Body> {
        response
    }

    async fn error(&self) -> Response<Body> {
        Response::builder()
            .status(StatusCode::INTERNAL_SERVER_ERROR)
            .body(Body::empty())
            .unwrap()
    }
}

#[allow(dead_code)]
fn bytes_to_string(bytes: Vec<u8>) -> Result<String, std::string::FromUtf8Error> {
    String::from_utf8(bytes)
}

/*
async fn body_to_string(body: Body) -> Result<String, ()> {
    match product_os_request::to_bytes(body).await {
        Ok(body_bytes) => {
            match String::from_utf8(body_bytes.to_vec()) {
                Ok(string) => Ok(string),
                Err(_) => Err(())
            }
        }
        Err(_) => Err(())
    }
}
*/

/// Preserve the original query string for upstream forwarding.
///
/// `query_string_to_object` round-trips through JSON and drops Vite virtual-module
/// queries such as `vue&type=style&index=0&scoped=…&lang.css` (bare flags and
/// values without `=` are not valid JSON object fields).
fn upstream_query_for_request(original_query: &str) -> String {
    if original_query.is_empty() {
        return String::new();
    }
    original_query
        .split('&')
        .filter(|part| !part.is_empty() && !part.starts_with("WindowID=") && *part != "WindowID")
        .collect::<Vec<_>>()
        .join("&")
}

fn canonical_proxy_uri_string(uri: &Uri, browser_id: &str) -> String {
    let host = uri.host().unwrap_or("unknown");
    let protocol = infer_request_scheme(uri);
    let port = match uri.port() {
        None => String::new(),
        Some(p) => p.to_string(),
    };
    let path = uri.path();
    let query = uri.query().unwrap_or("");

    let mut modified_request_uri_string = String::new();
    modified_request_uri_string.push_str(protocol);
    modified_request_uri_string.push_str("://");
    modified_request_uri_string.push_str(host);
    if !port.is_empty() {
        modified_request_uri_string.push(':');
        modified_request_uri_string.push_str(port.as_str());
    }
    modified_request_uri_string.push_str(path);
    let upstream_query = upstream_query_for_request(query);
    if !upstream_query.is_empty() {
        modified_request_uri_string.push('?');
        modified_request_uri_string.push_str(upstream_query.as_str());
    }

    if modified_request_uri_string.ends_with("//") {
        if let Some(s) = modified_request_uri_string.strip_suffix("/") {
            modified_request_uri_string = s.to_string();
        }
    }

    if browser_id != UNKNOWN_BROWSER {
        modified_request_uri_string =
            append_window_id_to_url(modified_request_uri_string.as_str(), browser_id);
    }

    modified_request_uri_string
}

fn canonical_proxy_uri_hash(uri: &Uri, browser_id: &str) -> String {
    product_os_security::create_string_hash_hex(
        canonical_proxy_uri_string(uri, browser_id).as_str(),
    )
}

fn query_string_to_object(
    query_string_input: String,
    is_url: bool,
    decode: bool,
) -> serde_json::Map<String, Value> {
    let mut query_string = query_string_input.to_owned();

    if decode {
        query_string =
            product_os_urlencoding::decode(query_string_input.as_str()).unwrap_or_default();
    }

    if is_url {
        let parts = query_string.split('?').collect::<Vec<&str>>();
        query_string = match parts.len() {
            2 => String::from(parts.get(1).unwrap().to_owned()),
            _ => String::new(),
        };
    }

    let mut object_string = String::new();
    object_string.push_str("{\"");
    object_string.push_str(
        query_string
            .replace("&", "\",\"")
            .replace("=", "\":\"")
            .as_str(),
    );
    object_string.push_str("\"}");

    let object = match serde_json::from_str(object_string.as_str()) {
        Ok(v) => v,
        Err(_) => serde_json::Value::Object(serde_json::Map::new()),
    };

    match object {
        Value::Object(o) => o,
        _ => serde_json::Map::new(),
    }
}

#[cfg(test)]
mod upstream_query_tests {
    use super::upstream_query_for_request;

    #[test]
    fn upstream_query_preserves_vite_style_module_query() {
        let query = "vue&type=style&index=0&scoped=3900c495&lang.css";
        assert_eq!(upstream_query_for_request(query), query);
    }

    #[test]
    fn upstream_query_preserves_vite_timestamp_and_strips_window_id() {
        let query = "t=1782008800806&WindowID=win-abc";
        assert_eq!(upstream_query_for_request(query), "t=1782008800806");
    }

    #[test]
    fn upstream_query_empty_for_blank_input() {
        assert_eq!(upstream_query_for_request(""), "");
    }
}

#[cfg(test)]
mod canonical_proxy_uri_hash_tests {
    use super::{canonical_proxy_uri_hash, canonical_proxy_uri_string, upstream_query_for_request};
    use crate::automation_navigation::append_window_id_to_url;
    use product_os_request::Uri;
    use std::str::FromStr;

    fn legacy_before_hash(uri: &Uri, browser_id: &str) -> String {
        let host = uri.host().unwrap_or("unknown");
        let protocol = super::infer_request_scheme(uri);
        let port = match uri.port() {
            None => String::new(),
            Some(p) => p.to_string(),
        };
        let path = uri.path();
        let query = uri.query().unwrap_or("");

        let mut modified_request_uri_string = String::new();
        modified_request_uri_string.push_str(protocol);
        modified_request_uri_string.push_str("://");
        modified_request_uri_string.push_str(host);
        if !port.is_empty() {
            modified_request_uri_string.push(':');
            modified_request_uri_string.push_str(port.as_str());
        }
        modified_request_uri_string.push_str(path);
        let upstream_query = upstream_query_for_request(query);
        if !upstream_query.is_empty() {
            modified_request_uri_string.push('?');
            modified_request_uri_string.push_str(upstream_query.as_str());
        }

        if modified_request_uri_string.ends_with("//") {
            if let Some(s) = modified_request_uri_string.strip_suffix("/") {
                modified_request_uri_string = s.to_string();
            }
        }

        if browser_id != crate::automation_navigation::UNKNOWN_BROWSER {
            modified_request_uri_string =
                append_window_id_to_url(modified_request_uri_string.as_str(), browser_id);
        }

        product_os_security::create_string_hash_hex(modified_request_uri_string.as_str())
    }

    #[test]
    fn canonical_proxy_uri_hash_matches_before_style_computation() {
        let uri =
            Uri::from_str("http://127.0.0.1:5173/app.js?t=1782008800806&WindowID=win-abc").unwrap();
        let browser_id = "win-abc";

        assert_eq!(
            canonical_proxy_uri_hash(&uri, browser_id),
            legacy_before_hash(&uri, browser_id)
        );
        assert_eq!(
            canonical_proxy_uri_string(&uri, browser_id),
            "http://127.0.0.1:5173/app.js?t=1782008800806"
        );
    }

    #[test]
    fn canonical_proxy_uri_hash_ignores_unknown_browser_window_id() {
        let uri = Uri::from_str("http://example.com/assets/app.css").unwrap();
        let browser_id = crate::automation_navigation::UNKNOWN_BROWSER;

        assert_eq!(
            canonical_proxy_uri_hash(&uri, browser_id),
            legacy_before_hash(&uri, browser_id)
        );
        assert_eq!(
            canonical_proxy_uri_string(&uri, browser_id),
            "http://example.com/assets/app.css"
        );
    }
}

#[cfg(test)]
mod proxy_cache_header_tests {
    use crate::cache::CachedResponse;
    use product_os_request::StatusCode;
    use product_os_server::{BodyBytes as Body, Response};
    use std::collections::HashMap;

    #[test]
    fn cached_response_headers_are_used_for_cache_hit_response() {
        let mut cached_headers = HashMap::new();
        cached_headers.insert("content-type".to_string(), "text/css".to_string());
        cached_headers.insert(
            "cache-control".to_string(),
            "public, max-age=3600".to_string(),
        );

        let cached_response = CachedResponse {
            headers: cached_headers,
            content: b"body { color: red; }".to_vec(),
        };

        let mut response = Response::builder().status(StatusCode::OK);
        for (name, value) in &cached_response.headers {
            response = response.header(name.as_str(), value.as_str());
        }
        let response = response
            .body(Body::from(cached_response.content.clone()))
            .unwrap();

        assert_eq!(
            response
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok()),
            Some("text/css")
        );
        assert_eq!(
            response
                .headers()
                .get("cache-control")
                .and_then(|v| v.to_str().ok()),
            Some("public, max-age=3600")
        );
        assert!(!response.headers().contains_key("host"));
    }
}

#[cfg(test)]
mod websocket_bootstrap_tests {
    use super::{is_bootstrap_shell_path, is_websocket_upgrade_request};
    use product_os_request::{HeaderMap, HeaderValue};

    #[test]
    fn websocket_upgrade_is_not_bootstrap_document_request() {
        let mut headers = HeaderMap::new();
        headers.insert("upgrade", HeaderValue::from_static("websocket"));
        headers.insert(
            "sec-websocket-key",
            HeaderValue::from_static("dGhlIHNhbXBsZSBub25jZQ=="),
        );
        assert!(is_websocket_upgrade_request(&headers));
        assert!(is_bootstrap_shell_path("/oOPb3ZXdiYXL7oFKooHp4rRNtQXqyYt"));
    }

    #[test]
    fn document_navigation_without_sec_fetch_dest_is_not_websocket() {
        let headers = HeaderMap::new();
        assert!(!is_websocket_upgrade_request(&headers));
    }
}

#[cfg(test)]
mod bootstrap_path_tests {
    use super::{
        ensure_request_uri_has_scheme, force_identity_upstream_encoding, infer_request_scheme,
        infer_request_scheme_from_host, is_bootstrap_shell_path,
    };
    use product_os_request::{HeaderMap, HeaderName, HeaderValue, Uri};
    use std::str::FromStr;

    #[test]
    fn infer_request_scheme_uses_explicit_scheme() {
        let http = Uri::from_str("http://127.0.0.1:5173/").unwrap();
        let https = Uri::from_str("https://example.com/").unwrap();
        assert_eq!(infer_request_scheme(&http), "http");
        assert_eq!(infer_request_scheme(&https), "https");
    }

    #[test]
    fn infer_request_scheme_defaults_to_http_for_non_tls_ports() {
        let vite = Uri::from_str("http://127.0.0.1:5173/").unwrap();
        assert_eq!(infer_request_scheme(&vite), "http");
    }

    #[test]
    fn infer_request_scheme_treats_wss_as_https() {
        let wss = Uri::from_str("wss://example.com/socket").unwrap();
        assert_eq!(infer_request_scheme(&wss), "https");
    }

    #[test]
    fn ensure_request_uri_has_scheme_prefixes_loopback_dev_server() {
        let uri = Uri::from_str("http://127.0.0.1:5173/").unwrap();
        assert_eq!(
            ensure_request_uri_has_scheme(&uri, "127.0.0.1:5173/", None),
            Some("http://127.0.0.1:5173/".to_string())
        );
    }

    #[test]
    fn ensure_request_uri_has_scheme_uses_host_header_for_path_only_websocket() {
        let uri = Uri::from_str("/Uor9q67lUAtr61Et3Cq5rd6VZ6bmjo").unwrap();
        assert_eq!(
            ensure_request_uri_has_scheme(
                &uri,
                "/Uor9q67lUAtr61Et3Cq5rd6VZ6bmjo",
                Some("bootstrap.local"),
            ),
            Some("https://bootstrap.local/Uor9q67lUAtr61Et3Cq5rd6VZ6bmjo".to_string())
        );
        assert!(Uri::from_str(
            ensure_request_uri_has_scheme(
                &uri,
                "/Uor9q67lUAtr61Et3Cq5rd6VZ6bmjo",
                Some("bootstrap.local"),
            )
            .unwrap()
            .as_str()
        )
        .is_ok());
    }

    #[test]
    fn path_only_request_preserves_custom_port_from_host_header() {
        let uri = Uri::from_str("/admin").unwrap();
        let reconstructed =
            ensure_request_uri_has_scheme(&uri, "/admin", Some("172.16.1.169:4173"))
                .expect("custom-port request URI");
        let parsed = Uri::from_str(&reconstructed).expect("valid custom-port URI");

        assert_eq!(reconstructed, "http://172.16.1.169:4173/admin");
        assert_eq!(parsed.host(), Some("172.16.1.169"));
        assert_eq!(parsed.port_u16(), Some(4173));
    }

    #[test]
    fn request_scheme_inference_handles_ipv6_authorities() {
        assert_eq!(infer_request_scheme_from_host("[::1]:4173"), "http");
        assert_eq!(infer_request_scheme_from_host("[::1]:443"), "https");
    }

    #[test]
    fn proxy_forces_identity_response_from_upstream() {
        let mut headers = HeaderMap::new();
        headers.insert(
            HeaderName::from_static("accept-encoding"),
            HeaderValue::from_static("gzip, deflate"),
        );

        force_identity_upstream_encoding(&mut headers);

        assert!(!headers.contains_key("accept-encoding"));
    }

    #[test]
    fn bootstrap_shell_paths_are_document_roots_only() {
        assert!(is_bootstrap_shell_path("/"));
        assert!(is_bootstrap_shell_path(""));
        assert!(is_bootstrap_shell_path("/c-abc123"));
        assert!(is_bootstrap_shell_path("/ws-legacy-id/"));
        assert!(is_bootstrap_shell_path("/Kp4mN8qR2vXyZaBcDeFg"));
        assert!(!is_bootstrap_shell_path("/c-abc123/automation.js"));
        assert!(!is_bootstrap_shell_path(
            "/Kp4mN8qR2vXyZaBcDeFg/scripts/a.js"
        ));
        assert!(!is_bootstrap_shell_path("/c-abc123/socket/ws"));
        assert!(!is_bootstrap_shell_path("/other/path"));
    }
}

#[cfg(test)]
mod compression_tests {
    use super::BrowserProxyMiddlewareHandler;

    #[test]
    fn looks_zstd_detects_frame_magic() {
        let compressed = zstd::encode_all(&b"(function(){return 1;})();"[..], 3).unwrap();
        assert!(BrowserProxyMiddlewareHandler::looks_zstd(&compressed));
        assert!(!BrowserProxyMiddlewareHandler::looks_zstd(
            b"plain javascript"
        ));
    }

    #[test]
    fn zstd_roundtrip_preserves_script_bytes() {
        let script = b"(function(){window.dataLayer=window.dataLayer||[];})();";
        let compressed = zstd::encode_all(&script[..], 3).unwrap();
        assert!(BrowserProxyMiddlewareHandler::looks_zstd(&compressed));
        assert_eq!(&zstd::decode_all(compressed.as_slice()).unwrap(), script);
    }
}
