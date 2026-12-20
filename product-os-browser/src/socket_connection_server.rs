use crate::logging;
use crate::BrowserHelper;
use std::collections::HashMap;

use async_trait::async_trait;
use product_os_request::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use product_os_server::shared::{
    ClientAddr, IntoResponse, Message, State, WebSocket, WebSocketUpgrade,
};
use product_os_server::RequestData;

use futures_util::{
    sink::SinkExt,
    stream::{SplitSink, SplitStream, StreamExt},
};

use parking_lot::Mutex;
use product_os_log_trace::LogTrace;
use product_os_random::RandomGenerator;
use product_os_routing::BeforeResult;
use product_os_utilities::ProductOSError;
use regex::Regex;
use serde_json::Value;
use tokio::sync::{mpsc, Notify};

/// Observable lifecycle of the primary document automation transport.
///
/// A transport is intentionally not considered usable until it has completed the
/// registration ping/bong handshake (`Ready`). This prevents callers from sending
/// actions to a socket that merely completed a TCP/WebSocket upgrade.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportLifecycle {
    #[default]
    Connecting,
    Registered,
    Ready,
    Recovering,
    Failed,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransportDiagnostics {
    pub lifecycle: TransportLifecycle,
    pub generation: u64,
    pub retry_count: u32,
    /// Version selected during the page transport registration handshake. `0` denotes a
    /// pre-negotiation (legacy) page script, which remains supported for compatibility.
    pub protocol_version: u16,
    /// Capabilities mutually supported by this server and the currently attached page script.
    pub capabilities: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure_phase: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Default)]
struct WindowSession {
    /// Stable automation session id — same as `window_id`; survives transport reconnects.
    generation: u64,
    ready: bool,
    socket_instance: Option<String>,
    lifecycle: TransportLifecycle,
    retry_count: u32,
    failure_phase: Option<String>,
    last_error: Option<String>,
    protocol_version: u16,
    capabilities: Vec<String>,
}

#[derive(Clone, Debug)]
struct StoredMessage {
    payload: SocketPayload,
    stored_at: Instant,
}

/// Drop stale automation WS result payloads so orphaned windows cannot grow the store without bound.
const MESSAGE_STORE_TTL: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowTransportRole {
    /// Top-document WebSocket — owns tab automation session state.
    Primary,
    /// Subframe document WebSocket — isolated from primary; must never replace it.
    IframeDocument { parent_window_id: String },
}

#[derive(Clone, Debug)]
pub struct WindowSocketRegistration {
    pub replaced_existing_transport: bool,
    pub is_session_recovery: bool,
    pub session_generation: u64,
    pub transport_role: WindowTransportRole,
    /// Registry key used for this transport (may differ from tab `window_id` for iframe sockets).
    pub registry_key: String,
}

fn parse_confirm_window_socket_data(
    data: &Value,
    visible_window_socket: &str,
) -> (String, WindowTransportRole) {
    match data {
        Value::Object(obj) => {
            let window_id = obj
                .get("window_id")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(visible_window_socket)
                .to_string();
            let transport = obj
                .get("transport")
                .and_then(|v| v.as_str())
                .unwrap_or("primary");
            let role = match transport {
                "iframe_document" => WindowTransportRole::IframeDocument {
                    parent_window_id: obj
                        .get("parent_window_id")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or(visible_window_socket)
                        .to_string(),
                },
                _ => WindowTransportRole::Primary,
            };
            (window_id, role)
        }
        Value::String(url_identifier) => {
            let window_id = if url_identifier.is_empty() {
                visible_window_socket.to_string()
            } else {
                url_identifier.clone()
            };
            (window_id, WindowTransportRole::Primary)
        }
        _ => (
            visible_window_socket.to_string(),
            WindowTransportRole::Primary,
        ),
    }
}

fn iframe_document_registry_key(
    window_id: &str,
    parent_window_id: &str,
    socket_instance: &str,
) -> String {
    if window_id != parent_window_id {
        window_id.to_string()
    } else {
        format!("{parent_window_id}::iframe::{socket_instance}")
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SocketPayload {
    pub instruction_identifier: String,
    pub instruction_type: String,
    pub instruction_kind: String,
    pub next_identifier: Option<String>,
    pub related_identifier: Option<String>,
    pub window_id: String,
    // The connection's socket instance is bound out-of-band when the server accepts
    // the WebSocket; older page bundles omit this redundant payload field.
    #[serde(default)]
    pub socket_instance: String,
    #[serde(default = "default_null_data")]
    pub data: Value,
    pub content_type: String,
    // Registration is bound to the accepted automation socket's opaque origin route. Older
    // bootstrap/iframe bundles omit this redundant field in their confirmation frame; normal
    // post-registration messages still undergo the strict origin comparison in process_message.
    #[serde(default)]
    pub origin: String,
    pub source: String,
    pub message_count: usize,
    /// Additive v1 transport contract. Absent fields identify a legacy injected script.
    #[serde(default)]
    pub protocol_version: Option<u16>,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

const AUTOMATION_PROTOCOL_VERSION: u16 = 1;
const AUTOMATION_PROTOCOL_CAPABILITIES: &[&str] = &[
    "page_diagnostics",
    "transport_reconnect",
    "navigation_correlation",
];

fn default_null_data() -> Value {
    Value::Null
}

fn parse_socket_payload(text: &str) -> Result<SocketPayload, serde_json::Error> {
    match serde_json::from_str::<SocketPayload>(text) {
        Ok(payload) => Ok(payload),
        Err(error) => {
            if !error.to_string().contains("missing field `data`") {
                return Err(error);
            }
            let mut value: Value = serde_json::from_str(text)?;
            if let Some(obj) = value.as_object_mut() {
                obj.entry("data".to_string()).or_insert(Value::Null);
            }
            serde_json::from_value(value)
        }
    }
}

/// Preview string for automation WS logs (redacts sensitive instruction payloads).
pub fn automation_ws_data_preview(payload: &SocketPayload) -> String {
    match payload.instruction_type.as_str() {
        "confirm_constructed_content" | "page_snapshot" | "eval_result" | "error" => {
            if payload.instruction_type == "page_snapshot" {
                let elements = payload
                    .data
                    .get("elements")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                let excerpt_bytes = payload
                    .data
                    .get("text_excerpt")
                    .or_else(|| payload.data.get("textExcerpt"))
                    .and_then(Value::as_str)
                    .map_or(0, str::len);
                let truncated = payload
                    .data
                    .get("truncated")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let snapshot_duration_ms = payload
                    .data
                    .get("snapshot_duration_ms")
                    .or_else(|| payload.data.get("snapshotDurationMs"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let snapshot_diagnostics = payload.data.get("diagnostics");
                let action_text_matches = snapshot_diagnostics
                    .and_then(|value| value.get("action_text_matches"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let action_text_fallback_count = snapshot_diagnostics
                    .and_then(|value| value.get("action_text_fallback_count"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let disabled_action_text_matches = snapshot_diagnostics
                    .and_then(|value| value.get("disabled_action_text_matches"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let exact_continue_count =
                    payload
                        .data
                        .get("elements")
                        .and_then(Value::as_array)
                        .map(|elements| {
                            elements
                                .iter()
                                .filter(|element| {
                                    ["name", "label", "text"].into_iter().any(|key| {
                                        element.get(key).and_then(Value::as_str).is_some_and(
                                            |text| text.trim().eq_ignore_ascii_case("continue"),
                                        )
                                    })
                                })
                                .count()
                        })
                        .unwrap_or(0);
                let iframe_count = snapshot_diagnostics
                    .and_then(|value| value.get("iframe_count"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let accessible_iframe_count = snapshot_diagnostics
                    .and_then(|value| value.get("accessible_iframe_count"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let unavailable_iframe_count = snapshot_diagnostics
                    .and_then(|value| value.get("unavailable_iframe_count"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let iframe_scan_truncated = snapshot_diagnostics
                    .and_then(|value| value.get("iframe_scan_truncated"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                return format!(
                    "elements={elements}, excerpt_bytes={excerpt_bytes}, truncated={truncated}, snapshot_duration_ms={snapshot_duration_ms}, action_text_matches={action_text_matches}, action_text_fallback_count={action_text_fallback_count}, disabled_action_text_matches={disabled_action_text_matches}, exact_continue_count={exact_continue_count}, iframes={iframe_count}, accessible_iframes={accessible_iframe_count}, unavailable_iframes={unavailable_iframe_count}, iframe_scan_truncated={iframe_scan_truncated}"
                );
            }
            String::from("<omitted>")
        }
        "type_text" | "confirm_type" => String::from("<redacted>"),
        "confirm_url" | "get_url" => {
            let raw = payload
                .data
                .as_str()
                .or_else(|| payload.data.get("url").and_then(Value::as_str));
            raw.and_then(|value| url::Url::parse(value).ok())
                .map(|url| url.origin().ascii_serialization())
                .unwrap_or_else(|| "<url omitted>".to_string())
        }
        "automation_transport" => {
            let transport =
                safe_automation_transport(payload.data.get("transport").and_then(Value::as_str));
            let state =
                safe_automation_transport_state(payload.data.get("state").and_then(Value::as_str));
            let bridge = payload
                .data
                .get("bridge")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let worker_socket = payload
                .data
                .get("worker_socket")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            format!(
                "transport={transport}, state={state}, bridge={bridge}, worker_socket={worker_socket}"
            )
        }
        _ => String::from("<omitted>"),
    }
}

fn safe_automation_transport(value: Option<&str>) -> &'static str {
    match value {
        Some("document") => "document",
        Some("shared_worker") => "shared_worker",
        _ => "unknown",
    }
}

fn safe_automation_transport_state(value: Option<&str>) -> &'static str {
    match value {
        None => "established",
        Some("established") => "established",
        Some("worker_port_created") => "worker_port_created",
        Some("worker_construction_failed") => "worker_construction_failed",
        Some("worker_active_socket_pending") => "worker_active_socket_pending",
        Some("worker_socket_connected") => "worker_socket_connected",
        Some("worker_socket_disconnected") => "worker_socket_disconnected",
        Some("fallback_waiting_for_document") => "fallback_waiting_for_document",
        Some("fallback_activation_requested") => "fallback_activation_requested",
        Some("bridge_initialized") => "bridge_initialized",
        _ => "unknown",
    }
}

fn spawn_window_send_task(
    mut sink: SplitSink<WebSocket, Message>,
    mut rx: mpsc::Receiver<Message>,
) {
    tokio::spawn(async move {
        while let Some(message) = rx.recv().await {
            if sink.send(message).await.is_err() {
                break;
            }
        }
    });
}

fn log_automation_ws(_direction: &str, payload: &SocketPayload) {
    let _data_preview = automation_ws_data_preview(payload);
}

pub async fn socket_server_handler(
    ws: WebSocketUpgrade,
    ClientAddr(address): ClientAddr,
    State(socket_manager): State<Arc<SocketConnectionServer>>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, address, socket_manager))
}

const REGISTER_WINDOW_SOCKET_ATTEMPTS: u32 = 5;
const REGISTER_WINDOW_SOCKET_SETTLE_MS: u64 = 400;
const REGISTER_WINDOW_SOCKET_CONFIRM_TIMEOUT: Duration = Duration::from_secs(6);
const VISIBLE_WINDOW_SOCKET_TIMEOUT: Duration = Duration::from_secs(30);
const STARTUP_RETRY_BACKOFF_MS: [u64; 3] = [100, 250, 750];

enum RegisterWindowSocketOutcome {
    Registered,
    Retry(WebSocket),
    Failed,
}

async fn complete_window_socket_registration(
    mut socket: WebSocket,
    address: SocketAddr,
    socket_manager: &Arc<SocketConnectionServer>,
    visible_window_socket: &str,
    socket_instance: &str,
    instruction: &str,
    _attempt: u32,
) -> RegisterWindowSocketOutcome {
    let _registration_started = Instant::now();
    if socket
        .send(Message::Text(instruction.into()))
        .await
        .is_err()
    {
        if browser_socket_diagnostics_enabled() {}
        return RegisterWindowSocketOutcome::Failed;
    }
    if browser_socket_diagnostics_enabled() {}

    let confirm_deadline = tokio::time::Instant::now() + REGISTER_WINDOW_SOCKET_CONFIRM_TIMEOUT;
    while tokio::time::Instant::now() < confirm_deadline {
        let remaining = confirm_deadline.saturating_duration_since(tokio::time::Instant::now());
        let received = match tokio::time::timeout(remaining, socket.recv()).await {
            Ok(Some(Ok(message))) => message,
            Ok(Some(Err(_e))) => {
                if browser_socket_diagnostics_enabled() {}
                return RegisterWindowSocketOutcome::Failed;
            }
            Ok(None) => {
                if browser_socket_diagnostics_enabled() {}
                return RegisterWindowSocketOutcome::Failed;
            }
            Err(_) => {
                if browser_socket_diagnostics_enabled() {}
                return RegisterWindowSocketOutcome::Retry(socket);
            }
        };

        let message_text = match received.into_text() {
            Ok(text) => text,
            Err(_e) => {
                return RegisterWindowSocketOutcome::Failed;
            }
        };

        let mut payload = match parse_socket_payload(message_text.as_str()) {
            Ok(payload) => payload,
            Err(_e) => {
                if browser_socket_diagnostics_enabled() {
                    // serde_json errors report structure and position only; never log the
                    // browser-provided message because it can contain page/session data.
                }
                continue;
            }
        };

        socket_manager
            .protocol_mask
            .normalize_payload_fields(&mut payload.instruction_type, &mut payload.instruction_kind);

        if payload.instruction_type != "confirm_window_socket" {
            if browser_socket_diagnostics_enabled() {
                if payload.instruction_type == "automation_transport" {
                    let _transport = safe_automation_transport(
                        payload.data.get("transport").and_then(Value::as_str),
                    );
                    let _state = safe_automation_transport_state(
                        payload.data.get("state").and_then(Value::as_str),
                    );
                } else {
                }
            }
            continue;
        }

        let (window_id, transport_role) =
            parse_confirm_window_socket_data(&payload.data, visible_window_socket);
        if browser_socket_diagnostics_enabled() {}

        let (window_socket, receiver) = socket.split();
        match socket_manager.add_window_socket(
            window_id.as_str(),
            socket_instance,
            Some(window_socket),
            transport_role,
        ) {
            Ok(registration) => {
                if registration.transport_role == WindowTransportRole::Primary {
                    socket_manager.record_negotiated_protocol(
                        registration.registry_key.as_str(),
                        payload.protocol_version,
                        payload.capabilities.as_slice(),
                    );
                }
                if registration.transport_role == WindowTransportRole::Primary {
                    if registration.is_session_recovery {
                    } else {
                    }
                } else {
                }
                let reader_key = registration.registry_key.clone();
                tokio::spawn(reader(
                    receiver,
                    address,
                    reader_key,
                    socket_instance.to_owned(),
                    socket_manager.clone(),
                ));
                if registration.transport_role == WindowTransportRole::Primary {
                    tokio::spawn(pinger(
                        registration.registry_key.clone(),
                        address,
                        socket_instance.to_owned(),
                        socket_manager.clone(),
                    ));
                    let sm = socket_manager.clone();
                    let wid = registration.registry_key.clone();
                    let registered_socket_instance = socket_instance.to_owned();
                    tokio::spawn(async move {
                        sm.finalize_session_registration(
                            wid,
                            registered_socket_instance,
                            registration.is_session_recovery,
                        )
                        .await;
                    });
                }
                return RegisterWindowSocketOutcome::Registered;
            }
            Err(_e) => {
                return RegisterWindowSocketOutcome::Failed;
            }
        }
    }

    RegisterWindowSocketOutcome::Retry(socket)
}

pub(crate) fn browser_socket_diagnostics_enabled() -> bool {
    std::env::var("PRODUCT_OS_BROWSER_BOOTSTRAP_DIAGNOSTICS").is_ok_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    })
}

/// Page-provided diagnostics are untrusted and can contain account data (for example, a
/// console error may echo a typed value). Keep only bounded structural metadata.
fn sanitize_page_diagnostic(
    kind: &str,
    message: Option<&str>,
    url: Option<&str>,
    details: &Value,
) -> (String, String, Option<String>, Value) {
    let kind = match kind {
        "page.runtime_error"
        | "page.unhandled_rejection"
        | "page.csp_violation"
        | "page.console_error"
        | "page.console_warn"
        | "page.console_info"
        | "page.console_log"
        | "page.console_debug"
        | "page.websocket_registered"
        | "page.websocket_close"
        | "page.websocket_error" => kind.to_owned(),
        _ => "page.diagnostic".to_owned(),
    };
    let origin = url
        .and_then(|value| url::Url::parse(value).ok())
        .filter(|value| matches!(value.scheme(), "http" | "https"))
        .map(|value| value.origin().ascii_serialization());

    let safe_details = match kind.as_str() {
        "page.runtime_error" | "page.unhandled_rejection" | "page.console_error" => {
            let mut safe = serde_json::Map::new();
            if kind == "page.runtime_error" {
                for key in ["line", "column"] {
                    if let Some(value) = details.get(key).and_then(Value::as_u64) {
                        safe.insert(key.to_owned(), Value::from(value));
                    }
                }
                if let Some(source_origin) = details
                    .get("source")
                    .and_then(Value::as_str)
                    .and_then(|value| url::Url::parse(value).ok())
                    .filter(|value| matches!(value.scheme(), "http" | "https"))
                    .map(|value| value.origin().ascii_serialization())
                {
                    safe.insert("sourceOrigin".to_owned(), Value::String(source_origin));
                }
            }
            if let Some(error_name) = safe_page_error_name(message.unwrap_or_default()) {
                safe.insert("errorName".to_owned(), Value::String(error_name.to_owned()));
            }
            let error_category = safe_page_error_category(message.unwrap_or_default());
            if error_category != "unclassified" {
                safe.insert(
                    "errorCategory".to_owned(),
                    Value::String(error_category.to_owned()),
                );
            }
            Value::Object(safe)
        }
        "page.csp_violation" => {
            let mut safe = serde_json::Map::new();
            if let Some(directive) = details
                .get("effectiveDirective")
                .or_else(|| details.get("directive"))
                .and_then(Value::as_str)
                .filter(|value| {
                    matches!(
                        *value,
                        "default-src"
                            | "script-src"
                            | "script-src-elem"
                            | "script-src-attr"
                            | "style-src"
                            | "style-src-elem"
                            | "style-src-attr"
                            | "img-src"
                            | "connect-src"
                            | "font-src"
                            | "object-src"
                            | "media-src"
                            | "frame-src"
                            | "frame-ancestors"
                            | "child-src"
                            | "worker-src"
                            | "manifest-src"
                            | "base-uri"
                            | "form-action"
                            | "upgrade-insecure-requests"
                            | "require-trusted-types-for"
                            | "trusted-types"
                    )
                })
            {
                safe.insert("directive".to_owned(), Value::String(directive.to_owned()));
            }
            if let Some(blocked_origin) = details
                .get("blockedUri")
                .and_then(Value::as_str)
                .and_then(|value| url::Url::parse(value).ok())
                .filter(|value| matches!(value.scheme(), "http" | "https"))
                .map(|value| value.origin().ascii_serialization())
            {
                safe.insert("blockedOrigin".to_owned(), Value::String(blocked_origin));
            }
            Value::Object(safe)
        }
        "page.websocket_registered" | "page.websocket_error" => {
            let mut safe = serde_json::Map::new();
            if let Some(value) = details
                .get("readyState")
                .and_then(Value::as_u64)
                .filter(|value| *value <= 3)
            {
                safe.insert("readyState".to_owned(), Value::from(value));
            }
            Value::Object(safe)
        }
        "page.websocket_close" => {
            let mut safe = serde_json::Map::new();
            if let Some(value) = details
                .get("code")
                .and_then(Value::as_u64)
                .filter(|value| (1000..=4999).contains(value))
            {
                safe.insert("code".to_owned(), Value::from(value));
            }
            if let Some(value) = details.get("wasClean").and_then(Value::as_bool) {
                safe.insert("wasClean".to_owned(), Value::Bool(value));
            }
            Value::Object(safe)
        }
        _ => Value::Null,
    };

    // Keep the runtime-error observer's existing object shape. Optional console
    // and CSP metadata has no value when every field was discarded.
    let safe_details = if matches!(kind.as_str(), "page.console_error" | "page.csp_violation")
        && safe_details.as_object().is_some_and(|map| map.is_empty())
    {
        Value::Null
    } else {
        safe_details
    };
    // Never persist page-controlled error or console text.
    (kind.clone(), kind, origin, safe_details)
}

fn safe_page_error_name(message: &str) -> Option<&'static str> {
    [
        "SyntaxError",
        "TypeError",
        "ReferenceError",
        "RangeError",
        "URIError",
        "EvalError",
        "AggregateError",
        "Error",
    ]
    .into_iter()
    .find(|name| message.contains(name))
}

/// Convert page-controlled text to a small fixed vocabulary. Never return or retain the text.
fn safe_page_error_category(message: &str) -> &'static str {
    let message = message.to_ascii_lowercase();
    if message.contains("invalid or unexpected token") {
        "invalid_or_unexpected_token"
    } else if message.contains("unexpected token") {
        "unexpected_token"
    } else if message.contains("failed to fetch") {
        "failed_to_fetch"
    } else if message.contains("load failed") {
        "load_failed"
    } else if message.contains("networkerror") || message.contains("network error") {
        "network_error"
    } else if message.contains("script error") {
        "script_error"
    } else if message.contains("out of memory") {
        "out_of_memory"
    } else if message.contains("permission denied") {
        "permission_denied"
    } else if message.contains("blocked by client") {
        "blocked_by_client"
    } else if message.contains("err_connection_refused") || message.contains("connection refused") {
        "connection_refused"
    } else if message.contains("cors policy") || message.contains("not allowed by cors") {
        "cors_blocked"
    } else {
        "unclassified"
    }
}

async fn handle_socket(
    socket: WebSocket,
    address: SocketAddr,
    socket_manager: Arc<SocketConnectionServer>,
) {
    let diagnostics = browser_socket_diagnostics_enabled();
    if diagnostics {}
    let visible_window_socket = match socket_manager.get_visible_window_socket() {
        Ok(Some(window_id)) => {
            if diagnostics {}
            Some(window_id)
        }
        Ok(None) => {
            if diagnostics {}
            let window = socket_manager
                .wait_for_visible_window_socket(VISIBLE_WINDOW_SOCKET_TIMEOUT)
                .await;
            if diagnostics {}
            window
        }
        Err(_error) => None,
    };
    match visible_window_socket {
        None => if diagnostics {},
        Some(visible_window_socket) => {
            let socket_instance = RandomGenerator::get_random_string_one_time(
                10,
                &mut None::<product_os_random::RNG>,
            );

            if diagnostics {}

            tokio::time::sleep(Duration::from_millis(REGISTER_WINDOW_SOCKET_SETTLE_MS)).await;

            let mut socket = Some(socket);
            let mut registered = false;
            for attempt in 1..=REGISTER_WINDOW_SOCKET_ATTEMPTS {
                let Some(active_socket) = socket.take() else {
                    break;
                };

                let (instruction_type, instruction_kind) = socket_manager
                    .protocol_mask
                    .mask_payload_fields("register_window_socket", "server_action");

                let register_window_socket_instruction = SocketPayload {
                    instruction_identifier: RandomGenerator::get_random_string_one_time(
                        8,
                        &mut None::<product_os_random::RNG>,
                    ),
                    instruction_type,
                    instruction_kind,
                    next_identifier: None,
                    related_identifier: None,
                    socket_instance: socket_instance.to_owned(),
                    window_id: visible_window_socket.to_owned(),
                    data: Value::String(visible_window_socket.to_owned()),
                    content_type: String::from("text/plain"),
                    origin: socket_manager.get_origin_identifier().to_string(),
                    source: String::from("server"),
                    message_count: 0,
                    protocol_version: Some(AUTOMATION_PROTOCOL_VERSION),
                    capabilities: AUTOMATION_PROTOCOL_CAPABILITIES
                        .iter()
                        .map(|capability| (*capability).to_string())
                        .collect(),
                };

                let instruction = match serde_json::to_string(&register_window_socket_instruction) {
                    Ok(instruction) => instruction,
                    Err(_e) => {
                        break;
                    }
                };

                match complete_window_socket_registration(
                    active_socket,
                    address,
                    &socket_manager,
                    visible_window_socket.as_str(),
                    socket_instance.as_str(),
                    instruction.as_str(),
                    attempt,
                )
                .await
                {
                    RegisterWindowSocketOutcome::Registered => {
                        registered = true;
                        break;
                    }
                    RegisterWindowSocketOutcome::Retry(retry_socket) => {
                        socket = Some(retry_socket);
                        if attempt < REGISTER_WINDOW_SOCKET_ATTEMPTS {
                            tokio::time::sleep(Duration::from_millis(400)).await;
                        }
                    }
                    RegisterWindowSocketOutcome::Failed => break,
                }
            }

            if !registered {
                if diagnostics {}
            }
        }
    }

    /*
    // If any one of the tasks exit, abort the other.
    tokio::select! {
        rv_a = (&mut window_socket) => {
            receiver.abort();
        },
        rv_b = (&mut receiver) => {
            window_socket.abort();
        }
    }
    */
}

async fn reader(
    mut receiver: SplitStream<WebSocket>,
    address: SocketAddr,
    window_id: String,
    socket_instance: String,
    socket_manager: Arc<SocketConnectionServer>,
) {
    let mut count = 0;

    while let Some(Ok(message)) = receiver.next().await {
        count += 1;
        tokio::spawn(read_message(
            count,
            message,
            address,
            socket_manager.clone(),
        ));
    }

    logging::log_ws_disconnected(&socket_manager.log_trace);
    socket_manager
        .mark_window_socket_disconnected_for_instance(window_id.as_str(), socket_instance.as_str());
}

async fn read_message(
    count: i32,
    message: Message,
    address: SocketAddr,
    socket_manager: Arc<SocketConnectionServer>,
) {
    match socket_manager
        .process_message(count, message, address)
        .await
    {
        Ok(_) => {}
        Err(_e) => {}
    }
}

async fn pinger(
    window_id: String,
    _address: SocketAddr,
    pinger_socket_instance: String,
    socket_manager: Arc<SocketConnectionServer>,
) {
    // Registration has its own bing/bong verifier. Do not race that correlated
    // request with the periodic pinger: the page transport serializes actions,
    // and overlapping startup probes can consume each other's responses before
    // the session is marked Ready.
    while !socket_manager.is_session_ready(window_id.as_str()) {
        if !socket_manager.has_connected_window_socket(window_id.as_str()) {
            if browser_socket_diagnostics_enabled() {}
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if browser_socket_diagnostics_enabled() {}

    loop {
        let current_socket_instance = match socket_manager
            .window_socket_instance_identifiers
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => pinger_socket_instance.to_owned(),
            Some(window_socket_instance_identifiers_locked) => {
                match window_socket_instance_identifiers_locked.get(window_id.as_str()) {
                    None => pinger_socket_instance.to_owned(),
                    Some(socket_instance_identifier) => socket_instance_identifier.to_owned(),
                }
            }
        };

        if current_socket_instance != pinger_socket_instance {
            if browser_socket_diagnostics_enabled() {}
            break;
        }

        if browser_socket_diagnostics_enabled() {}
        match socket_manager
            .send_message_and_get_result(
                window_id.to_owned(),
                "bing",
                "server_action",
                serde_json::Value::Null,
                "text/plain",
                None,
                None,
                None,
            )
            .await
        {
            Ok(_) => {
                if browser_socket_diagnostics_enabled() {}
                ()
            }
            Err(_e) => {
                if browser_socket_diagnostics_enabled() {}
                break;
            }
        }

        // Keep this comfortably below the page-side stale-reconnect threshold
        // (___POS_STALE_RECONNECT_MS in automation_proxy_handler.js, 25s) so an
        // idle session keeps inbound fresh and never tears down a healthy socket
        // between pings. 10s gives the client ~2 pings of tolerance.
        tokio::time::sleep(core::time::Duration::from_millis(
            u64::try_from(10000).unwrap(),
        ))
        .await;
    }
}

#[derive(Clone)]
pub struct SocketConnectionServer {
    origin_identifier: String,
    protocol_mask: crate::automation_protocol::ProtocolMask,
    diagnostic_browser_id: String,
    diagnostic_observer: Option<Arc<dyn crate::helper::BrowserNetworkObserver>>,
    log_trace: LogTrace,

    visible_window_socket: Arc<Mutex<Option<String>>>,
    /// Wakes WebSocket handlers that connect before the browser publishes its first tab id.
    visible_window_event: Arc<Notify>,
    /// Primary top-document transports keyed by tab `window_id`.
    window_sockets: Arc<Mutex<HashMap<String, Option<mpsc::Sender<Message>>>>>,
    /// Isolated subframe document transports — never replace [`Self::window_sockets`].
    iframe_document_sockets: Arc<Mutex<HashMap<String, Option<mpsc::Sender<Message>>>>>,
    /// Maps iframe registry keys to their parent tab `window_id` for cleanup.
    iframe_document_parents: Arc<Mutex<HashMap<String, String>>>,
    window_socket_instance_identifiers: Arc<Mutex<HashMap<String, String>>>,
    window_sessions: Arc<Mutex<HashMap<String, WindowSession>>>,
    /// Event wakeups shared by requests for a tab; state is always rechecked after waking.
    window_events: Arc<Mutex<HashMap<String, Arc<Notify>>>>,

    message_store: Arc<Mutex<HashMap<String, StoredMessage>>>,

    inward_message_counters: Arc<Mutex<HashMap<String, usize>>>,
    outward_message_counters: Arc<Mutex<HashMap<String, usize>>>,

    // Modifications
    add_headers_on_url_match: Arc<Mutex<HashMap<String, (Regex, HashMap<String, String>)>>>,
    remove_headers_on_url_match: Arc<Mutex<HashMap<String, (Regex, Vec<String>)>>>,

    // Data Store
    request_headers_store: Arc<Mutex<HashMap<String, HeaderMap>>>,
    response_headers_store: Arc<Mutex<HashMap<String, HeaderMap>>>,
    /// Last `window.location.href` reported per window (from confirm_url responses).
    last_window_urls: Arc<Mutex<HashMap<String, String>>>,
    last_window_titles: Arc<Mutex<HashMap<String, String>>>,
}

pub enum WindowWaitEvent {
    Message(SocketPayload),
    SessionChanged,
    Disconnected,
}

impl SocketConnectionServer {
    #[allow(dead_code)] // retained for callers that do not need page diagnostics.
    pub fn new(origin_identifier: Option<String>, protocol_masking_enabled: bool) -> Self {
        Self::new_with_diagnostic_observer(
            origin_identifier,
            protocol_masking_enabled,
            String::new(),
            None,
        )
    }

    pub fn new_with_diagnostic_observer(
        origin_identifier: Option<String>,
        protocol_masking_enabled: bool,
        diagnostic_browser_id: String,
        diagnostic_observer: Option<Arc<dyn crate::helper::BrowserNetworkObserver>>,
    ) -> Self {
        Self::new_with_diagnostic_observer_and_log_trace(
            origin_identifier,
            protocol_masking_enabled,
            diagnostic_browser_id,
            diagnostic_observer,
            LogTrace::noop(),
        )
    }

    pub fn new_with_diagnostic_observer_and_log_trace(
        origin_identifier: Option<String>,
        protocol_masking_enabled: bool,
        diagnostic_browser_id: String,
        diagnostic_observer: Option<Arc<dyn crate::helper::BrowserNetworkObserver>>,
        log_trace: LogTrace,
    ) -> Self {
        let origin = match origin_identifier {
            None => product_os_random::RandomGenerator::get_random_string_one_time(
                12,
                &mut None::<product_os_random::RNG>,
            ),
            Some(o) => o,
        };
        let protocol_mask = crate::automation_protocol::ProtocolMask::for_origin(
            origin.as_str(),
            protocol_masking_enabled,
        );

        Self {
            origin_identifier: origin,
            protocol_mask,
            diagnostic_browser_id,
            diagnostic_observer,
            log_trace,

            visible_window_socket: Arc::new(Mutex::new(None)),
            visible_window_event: Arc::new(Notify::new()),
            window_sockets: Arc::new(Mutex::new(HashMap::new())),
            iframe_document_sockets: Arc::new(Mutex::new(HashMap::new())),
            iframe_document_parents: Arc::new(Mutex::new(HashMap::new())),
            window_socket_instance_identifiers: Arc::new(Mutex::new(HashMap::new())),
            window_sessions: Arc::new(Mutex::new(HashMap::new())),
            window_events: Arc::new(Mutex::new(HashMap::new())),

            message_store: Arc::new(Mutex::new(HashMap::new())),
            inward_message_counters: Arc::new(Mutex::new(HashMap::new())),
            outward_message_counters: Arc::new(Mutex::new(HashMap::new())),

            add_headers_on_url_match: Arc::new(Mutex::new(HashMap::new())),
            remove_headers_on_url_match: Arc::new(Mutex::new(HashMap::new())),

            request_headers_store: Arc::new(Mutex::new(HashMap::new())),
            response_headers_store: Arc::new(Mutex::new(HashMap::new())),
            last_window_urls: Arc::new(Mutex::new(HashMap::new())),
            last_window_titles: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn set_last_window_url(&self, window_id: &str, url: &str) {
        if url.is_empty() || !url.starts_with("http") {
            return;
        }
        if let Some(mut urls) = self.last_window_urls.try_lock_for(Duration::from_secs(2)) {
            urls.insert(window_id.to_string(), url.to_string());
        }
    }

    pub fn set_last_window_title(&self, window_id: &str, title: &str) {
        if let Some(mut titles) = self.last_window_titles.try_lock_for(Duration::from_secs(2)) {
            titles.insert(window_id.to_string(), title.to_string());
        }
    }

    pub fn get_last_window_title(&self, window_id: &str) -> Option<String> {
        self.last_window_titles
            .try_lock_for(Duration::from_secs(2))
            .and_then(|titles| titles.get(window_id).cloned())
    }

    fn should_track_url_from_payload(&self, payload: &SocketPayload) -> bool {
        if payload.source != "client" {
            return false;
        }
        self.has_primary_window_socket(payload.window_id.as_str())
    }

    fn has_primary_window_socket(&self, window_id: &str) -> bool {
        self.window_sockets
            .try_lock_for(Duration::from_secs(2))
            .and_then(|sockets| sockets.get(window_id).map(|entry| entry.is_some()))
            .unwrap_or(false)
    }

    pub fn get_last_window_url(&self, window_id: &str) -> Option<String> {
        self.last_window_urls
            .try_lock_for(Duration::from_secs(2))
            .and_then(|urls| urls.get(window_id).cloned())
    }

    pub fn remove_window_socket(&self, identifier: &str) {
        if let Some(mut sockets) = self.window_sockets.try_lock_for(Duration::from_secs(2)) {
            sockets.remove(identifier);
        }
        if let Some(mut iframe_sockets) = self
            .iframe_document_sockets
            .try_lock_for(Duration::from_secs(2))
        {
            let iframe_keys: Vec<String> = self
                .iframe_document_parents
                .try_lock_for(Duration::from_secs(2))
                .map(|parents| {
                    parents
                        .iter()
                        .filter_map(|(key, parent)| {
                            if parent == identifier {
                                Some(key.clone())
                            } else {
                                None
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            for key in iframe_keys {
                iframe_sockets.remove(&key);
            }
        }
        if let Some(mut iframe_parents) = self
            .iframe_document_parents
            .try_lock_for(Duration::from_secs(2))
        {
            iframe_parents.retain(|_, parent| parent != identifier);
            iframe_parents.remove(identifier);
        }
        if let Some(mut instances) = self
            .window_socket_instance_identifiers
            .try_lock_for(Duration::from_secs(2))
        {
            instances.remove(identifier);
        }
        if let Some(mut sessions) = self.window_sessions.try_lock_for(Duration::from_secs(2)) {
            sessions.remove(identifier);
        }
        if let Some(mut visible) = self
            .visible_window_socket
            .try_lock_for(Duration::from_secs(2))
        {
            if visible.as_deref() == Some(identifier) {
                *visible = None;
            }
        }
        if let Some(mut urls) = self.last_window_urls.try_lock_for(Duration::from_secs(2)) {
            urls.remove(identifier);
        }
        if let Some(mut titles) = self.last_window_titles.try_lock_for(Duration::from_secs(2)) {
            titles.remove(identifier);
        }
        if let Some(mut events) = self.window_events.try_lock_for(Duration::from_secs(2)) {
            events.remove(identifier);
        }
        if let Some(mut counters) = self
            .inward_message_counters
            .try_lock_for(Duration::from_secs(2))
        {
            counters.remove(identifier);
        }
        if let Some(mut counters) = self
            .outward_message_counters
            .try_lock_for(Duration::from_secs(2))
        {
            counters.remove(identifier);
        }
        self.purge_window_messages(identifier);
        self.purge_window_header_stores(identifier);
    }

    fn purge_window_messages(&self, window_id: &str) {
        if let Some(mut store) = self.message_store.try_lock_for(Duration::from_secs(2)) {
            store.retain(|_, stored| stored.payload.window_id != window_id);
        }
    }

    fn purge_window_header_stores(&self, window_id: &str) {
        let uris: Vec<String> = self
            .last_window_urls
            .try_lock_for(Duration::from_secs(2))
            .and_then(|urls| urls.get(window_id).cloned())
            .into_iter()
            .collect();
        if uris.is_empty() {
            return;
        }
        if let Some(mut request_headers) = self
            .request_headers_store
            .try_lock_for(Duration::from_secs(2))
        {
            for uri in &uris {
                request_headers.remove(uri);
            }
        }
        if let Some(mut response_headers) = self
            .response_headers_store
            .try_lock_for(Duration::from_secs(2))
        {
            for uri in &uris {
                response_headers.remove(uri);
            }
        }
    }

    fn sweep_expired_messages(&self, store: &mut HashMap<String, StoredMessage>) {
        let cutoff = Instant::now() - MESSAGE_STORE_TTL;
        store.retain(|_, stored| stored.stored_at >= cutoff);
    }

    fn notify_window_event(&self, identifier: &str) {
        let notifier = {
            let mut events = self.window_events.lock();
            events
                .entry(identifier.to_owned())
                .or_insert_with(|| Arc::new(Notify::new()))
                .clone()
        };
        notifier.notify_waiters();
    }

    /// Wait until a correlated result, transport generation change, or disconnect occurs.
    /// The notification is only a wakeup; the authoritative state is rechecked after it.
    pub async fn wait_for_message_or_window_event(
        &self,
        related_identifier: &str,
        window_id: &str,
        generation_at_send: u64,
        deadline: Instant,
    ) -> Result<WindowWaitEvent, ProductOSError> {
        let notifier = {
            let mut events = self.window_events.lock();
            events
                .entry(window_id.to_owned())
                .or_insert_with(|| Arc::new(Notify::new()))
                .clone()
        };

        loop {
            let notified = notifier.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            if let Ok(payload) = self.get_message(related_identifier).await {
                if browser_socket_diagnostics_enabled()
                    && matches!(payload.instruction_type.as_str(), "bing" | "bong")
                {
                }
                return Ok(WindowWaitEvent::Message(payload));
            }
            if self.session_generation_changed(window_id, generation_at_send) {
                return Ok(WindowWaitEvent::SessionChanged);
            }
            if !self.has_connected_window_socket(window_id) {
                return Ok(WindowWaitEvent::Disconnected);
            }

            if tokio::time::timeout_at(deadline.into(), notified)
                .await
                .is_err()
            {
                return Err(ProductOSError::GenericError("No message found".into()));
            }
        }
    }

    pub fn get_origin_identifier(&self) -> &str {
        self.origin_identifier.as_str()
    }

    pub fn get_socket_instance_identifier(
        &self,
        window_id: &str,
    ) -> Result<String, ProductOSError> {
        match self
            .window_socket_instance_identifiers
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Unable to lock window_socket_instance_identifiers",
            ))),
            Some(window_socket_instance_identifiers_locked) => {
                match window_socket_instance_identifiers_locked.get(window_id) {
                    None => Err(ProductOSError::GenericError(format!(
                        "Unable to get socket instance identifier for window: {:?}",
                        window_id
                    ))),
                    Some(socket_instance_identifier) => Ok(socket_instance_identifier.to_owned()),
                }
            }
        }
    }

    pub fn get_header(&self, uri: &str, header: &str) -> Vec<String> {
        let mut results = vec![];

        match self
            .request_headers_store
            .try_lock_for(Duration::from_secs(10))
        {
            None => {}
            Some(request_headers_store) => match request_headers_store.get(uri) {
                None => {}
                Some(headers) => {
                    for value in headers.get_all(header).iter() {
                        results.push(String::from_utf8_lossy(value.as_bytes()).to_string());
                    }
                }
            },
        }

        match self
            .response_headers_store
            .try_lock_for(Duration::from_secs(10))
        {
            None => {}
            Some(response_headers_store) => match response_headers_store.get(uri) {
                None => {}
                Some(headers) => {
                    for value in headers.get_all(header).iter() {
                        results.push(String::from_utf8_lossy(value.as_bytes()).to_string());
                    }
                }
            },
        }

        results
    }

    pub fn add_headers_on_url_match(
        &self,
        url_match: &str,
        headers: HashMap<String, String>,
    ) -> Result<(), ProductOSError> {
        match self
            .add_headers_on_url_match
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock window_sockets",
            ))),
            Some(mut add_headers_locked) => {
                let url_matcher = match Regex::new(url_match) {
                    Ok(r) => r,
                    Err(e) => {
                        return Err(ProductOSError::GenericError(format!(
                            "Problem with matcher: {:?}",
                            e
                        )))
                    }
                };

                match add_headers_locked.insert(url_match.to_string(), (url_matcher, headers)) {
                    None => Ok(()),
                    Some(_) => Ok(()),
                }
            }
        }
    }

    #[allow(dead_code)]
    pub fn remove_headers_on_url_match(
        &self,
        url_match: &str,
        headers: Vec<String>,
    ) -> Result<(), ProductOSError> {
        match self
            .remove_headers_on_url_match
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock window_sockets",
            ))),
            Some(mut remove_headers_locked) => {
                let url_matcher = match Regex::new(url_match) {
                    Ok(r) => r,
                    Err(e) => {
                        return Err(ProductOSError::GenericError(format!(
                            "Problem with matcher: {:?}",
                            e
                        )))
                    }
                };

                match remove_headers_locked.insert(url_match.to_string(), (url_matcher, headers)) {
                    None => Ok(()),
                    Some(_) => Ok(()),
                }
            }
        }
    }

    pub fn add_window_socket(
        &self,
        identifier: &str,
        socket_instance: &str,
        window_socket: Option<SplitSink<WebSocket, Message>>,
        transport_role: WindowTransportRole,
    ) -> Result<WindowSocketRegistration, ProductOSError> {
        let transport_attached = window_socket.is_some();
        let registry_key = match &transport_role {
            WindowTransportRole::Primary => identifier.to_string(),
            WindowTransportRole::IframeDocument { parent_window_id } => {
                iframe_document_registry_key(identifier, parent_window_id.as_str(), socket_instance)
            }
        };

        let mut send_handle = window_socket.map(|sink| {
            let (tx, rx) = mpsc::channel::<Message>(64);
            spawn_window_send_task(sink, rx);
            tx
        });

        let mut replaced_existing_transport = false;
        if transport_role != WindowTransportRole::Primary {
            match self
                .iframe_document_sockets
                .try_lock_for(core::time::Duration::new(10, 0))
            {
                None => {
                    return Err(ProductOSError::GenericError(String::from(
                        "Failed to lock iframe_document_sockets",
                    )))
                }
                Some(mut iframe_sockets_locked) => {
                    if let WindowTransportRole::IframeDocument { parent_window_id } =
                        &transport_role
                    {
                        if let Some(mut parents) = self
                            .iframe_document_parents
                            .try_lock_for(core::time::Duration::new(10, 0))
                        {
                            parents.insert(registry_key.clone(), parent_window_id.clone());
                        }
                    }
                    replaced_existing_transport = iframe_sockets_locked
                        .insert(registry_key.clone(), send_handle.take())
                        .is_some();
                }
            }
        }

        if transport_role == WindowTransportRole::Primary {
            match self
                .window_socket_instance_identifiers
                .try_lock_for(core::time::Duration::new(10, 0))
            {
                None => {
                    return Err(ProductOSError::GenericError(String::from(
                        "Failed to lock window_socket_instance_identifiers",
                    )))
                }
                Some(mut window_socket_instance_identifiers_locked) => {
                    let _ = window_socket_instance_identifiers_locked
                        .insert(registry_key.clone(), socket_instance.to_string());
                }
            }
        }

        let (is_session_recovery, session_generation) =
            if transport_role == WindowTransportRole::Primary {
                match self
                    .window_sessions
                    .try_lock_for(core::time::Duration::new(10, 0))
                {
                    None => {
                        return Err(ProductOSError::GenericError(String::from(
                            "Failed to lock window_sessions",
                        )))
                    }
                    Some(mut sessions) => {
                        let session = sessions.entry(registry_key.clone()).or_default();
                        let is_recovery = transport_attached && session.generation > 0;

                        if transport_attached {
                            if is_recovery {
                                session.generation += 1;
                            } else if session.generation == 0 {
                                session.generation = 1;
                            }
                            session.ready = false;
                            session.socket_instance = Some(socket_instance.to_string());
                            session.lifecycle = TransportLifecycle::Registered;
                            session.retry_count = 0;
                            session.failure_phase = None;
                            session.last_error = None;
                        }

                        (is_recovery, session.generation)
                    }
                }
            } else {
                (false, 0)
            };

        if transport_role == WindowTransportRole::Primary {
            let init_counters = {
                let inward = self
                    .inward_message_counters
                    .try_lock_for(core::time::Duration::new(10, 0))
                    .ok_or_else(|| {
                        ProductOSError::GenericError(String::from(
                            "Failed to lock inward_message_counters",
                        ))
                    })?;
                let outward = self
                    .outward_message_counters
                    .try_lock_for(core::time::Duration::new(10, 0))
                    .ok_or_else(|| {
                        ProductOSError::GenericError(String::from(
                            "Failed to lock outward_message_counters",
                        ))
                    })?;
                !inward.contains_key(registry_key.as_str())
                    || !outward.contains_key(registry_key.as_str())
            };

            if init_counters {
                match self
                    .inward_message_counters
                    .try_lock_for(core::time::Duration::new(10, 0))
                {
                    None => {
                        return Err(ProductOSError::GenericError(String::from(
                            "Failed to lock inward_message_counters",
                        )))
                    }
                    Some(mut inward_message_counters_locked) => {
                        inward_message_counters_locked
                            .entry(registry_key.clone())
                            .or_insert(0);

                        match self
                            .outward_message_counters
                            .try_lock_for(core::time::Duration::new(10, 0))
                        {
                            None => {
                                return Err(ProductOSError::GenericError(String::from(
                                    "Failed to lock outward_message_counters",
                                )))
                            }
                            Some(mut outward_message_counters_locked) => {
                                outward_message_counters_locked
                                    .entry(registry_key.clone())
                                    .or_insert(0);
                            }
                        }
                    }
                }
            }
        }

        if transport_role == WindowTransportRole::Primary && is_session_recovery {
            if let Some(observer) = &self.diagnostic_observer {
                observer.record_diagnostic(
                    self.diagnostic_browser_id.as_str(),
                    "automation.transport_reconnected",
                    "automation WebSocket transport recovered",
                    self.get_last_window_url(registry_key.as_str()).as_deref(),
                    serde_json::json!({
                        "windowId": registry_key,
                        "generation": session_generation,
                    }),
                );
            }
        }

        if transport_role == WindowTransportRole::Primary {
            match self
                .window_sockets
                .try_lock_for(core::time::Duration::new(10, 0))
            {
                None => {
                    return Err(ProductOSError::GenericError(String::from(
                        "Failed to lock window_sockets",
                    )))
                }
                Some(mut window_sockets_locked) => {
                    replaced_existing_transport = window_sockets_locked
                        .insert(registry_key.clone(), send_handle.take())
                        .is_some();
                }
            }
            self.notify_window_event(registry_key.as_str());
        }

        let registration = WindowSocketRegistration {
            replaced_existing_transport,
            is_session_recovery,
            session_generation,
            transport_role,
            registry_key,
        };
        let role = match &registration.transport_role {
            WindowTransportRole::Primary => "primary",
            WindowTransportRole::IframeDocument { .. } => "iframe_document",
        };
        crate::events::window_transport_registered(
            &self.log_trace,
            role,
            transport_attached,
            registration.replaced_existing_transport,
            registration.is_session_recovery,
            registration.session_generation,
        );

        Ok(registration)
    }

    pub fn set_visible_window_socket(&self, identifier: &str) -> Result<(), ProductOSError> {
        match self
            .visible_window_socket
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => {
                return Err(ProductOSError::GenericError(String::from(
                    "Failed to lock visible window socket",
                )))
            }
            Some(mut visible_window_socket_locked) => {
                visible_window_socket_locked.replace(identifier.to_string());
            }
        }
        self.visible_window_event.notify_waiters();

        Ok(())
    }

    async fn wait_for_visible_window_socket(&self, timeout: Duration) -> Option<String> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.visible_window_event.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            match self.get_visible_window_socket() {
                Ok(Some(window_id)) => return Some(window_id),
                Ok(None) => {}
                Err(_error) => {}
            }

            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return None;
            }
        }
    }

    /// Returns true when the page has completed the automation WebSocket handshake.
    pub fn has_connected_window_socket(&self, identifier: &str) -> bool {
        match self
            .window_sockets
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => false,
            Some(window_sockets_locked) => {
                matches!(window_sockets_locked.get(identifier), Some(Some(_)))
            }
        }
    }

    /// Mark the live page socket as disconnected so callers wait for reconnect instead of using a dead sink.
    pub fn mark_window_socket_disconnected(&self, registry_key: &str) {
        let is_primary = match self
            .window_sockets
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => false,
            Some(mut window_sockets_locked) => {
                if let Some(entry) = window_sockets_locked.get_mut(registry_key) {
                    *entry = None;
                    true
                } else {
                    false
                }
            }
        };

        if !is_primary {
            if let Some(mut iframe_sockets) = self
                .iframe_document_sockets
                .try_lock_for(core::time::Duration::new(10, 0))
            {
                if let Some(entry) = iframe_sockets.get_mut(registry_key) {
                    *entry = None;
                }
            }
            return;
        }

        match self
            .window_sessions
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => {}
            Some(mut sessions) => {
                if let Some(session) = sessions.get_mut(registry_key) {
                    session.ready = false;
                    session.socket_instance = None;
                    session.lifecycle = if session.generation == 0 {
                        TransportLifecycle::Connecting
                    } else {
                        TransportLifecycle::Recovering
                    };
                }
            }
        }

        self.notify_window_event(registry_key);

        if let Some(observer) = &self.diagnostic_observer {
            observer.record_diagnostic(
                self.diagnostic_browser_id.as_str(),
                "automation.transport_disconnected",
                "automation WebSocket disconnected; waiting for reconnect",
                self.get_last_window_url(registry_key).as_deref(),
                serde_json::json!({"windowId": registry_key}),
            );
        }
    }

    /// Mark a transport disconnected only if it is still the registered instance.
    /// A replaced socket can finish closing after its successor is ready; its reader
    /// must not clear the successor's socket or readiness state.
    pub fn mark_window_socket_disconnected_for_instance(
        &self,
        registry_key: &str,
        socket_instance: &str,
    ) -> bool {
        let instances = match self
            .window_socket_instance_identifiers
            .try_lock_for(Duration::from_secs(2))
        {
            Some(instances) => instances,
            None => return false,
        };
        if instances.get(registry_key).map(String::as_str) != Some(socket_instance) {
            return false;
        }

        // Keep the instance guard until the state transition finishes so a new
        // registration cannot replace this transport between the check and update.
        self.mark_window_socket_disconnected(registry_key);
        true
    }

    fn mark_session_ready(&self, identifier: &str) {
        match self
            .window_sessions
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => {}
            Some(mut sessions) => {
                if let Some(session) = sessions.get_mut(identifier) {
                    session.ready = true;
                    session.lifecycle = TransportLifecycle::Ready;
                    session.failure_phase = None;
                    session.last_error = None;
                }
            }
        }
        self.notify_window_event(identifier);
    }

    /// Clear readiness only when the transport is still the one that initiated a navigation.
    /// A replacement document may register and become ready before the old page's navigation
    /// acknowledgement is consumed; a late unconditional invalidation would then strand that
    /// healthy replacement in Recovering state.
    pub fn invalidate_session_ready_if_generation(
        &self,
        identifier: &str,
        expected_generation: u64,
    ) -> bool {
        let invalidated = match self
            .window_sessions
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => false,
            Some(mut sessions) => match sessions.get_mut(identifier) {
                Some(session) if session.generation == expected_generation => {
                    session.ready = false;
                    session.lifecycle = TransportLifecycle::Recovering;
                    true
                }
                _ => false,
            },
        };
        if invalidated {
            self.notify_window_event(identifier);
        }
        invalidated
    }

    pub fn is_session_ready(&self, identifier: &str) -> bool {
        match self
            .window_sessions
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => false,
            Some(sessions) => sessions
                .get(identifier)
                .map(|s| s.ready && self.has_connected_window_socket(identifier))
                .unwrap_or(false),
        }
    }

    pub fn get_session_generation(&self, identifier: &str) -> u64 {
        match self
            .window_sessions
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => 0,
            Some(sessions) => sessions.get(identifier).map(|s| s.generation).unwrap_or(0),
        }
    }

    /// Snapshot the primary document transport state for diagnostics.
    pub fn transport_diagnostics(&self, identifier: &str) -> TransportDiagnostics {
        self.window_sessions
            .try_lock_for(Duration::from_secs(2))
            .and_then(|sessions| sessions.get(identifier).cloned())
            .map(|session| TransportDiagnostics {
                lifecycle: session.lifecycle,
                generation: session.generation,
                retry_count: session.retry_count,
                protocol_version: session.protocol_version,
                capabilities: session.capabilities,
                failure_phase: session.failure_phase,
                last_error: session.last_error,
            })
            .unwrap_or(TransportDiagnostics {
                lifecycle: TransportLifecycle::Failed,
                generation: 0,
                retry_count: 0,
                protocol_version: 0,
                capabilities: Vec::new(),
                failure_phase: Some("registration".into()),
                last_error: Some("no primary document transport registered".into()),
            })
    }

    /// Store the compatibility result advertised by the page during registration. Older
    /// injected scripts omit both fields and deliberately negotiate the legacy v0 contract.
    fn record_negotiated_protocol(
        &self,
        identifier: &str,
        client_version: Option<u16>,
        client_capabilities: &[String],
    ) {
        let Some(mut sessions) = self.window_sessions.try_lock_for(Duration::from_secs(2)) else {
            return;
        };
        let Some(session) = sessions.get_mut(identifier) else {
            return;
        };
        session.protocol_version = client_version.unwrap_or(0).min(AUTOMATION_PROTOCOL_VERSION);
        session.capabilities = AUTOMATION_PROTOCOL_CAPABILITIES
            .iter()
            .filter(|capability| {
                client_capabilities
                    .iter()
                    .any(|client| client == **capability)
            })
            .map(|capability| (*capability).to_string())
            .collect();
    }

    pub fn session_generation_changed(&self, identifier: &str, generation_at_send: u64) -> bool {
        generation_at_send > 0 && self.get_session_generation(identifier) != generation_at_send
    }

    /// Verify the page automation session responds after transport attach (bing/bong).
    pub async fn finalize_session_registration(
        &self,
        window_id: String,
        socket_instance: String,
        is_recovery: bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(25);
        let mut attempt = 0u32;

        while Instant::now() < deadline {
            attempt += 1;

            if !self.has_connected_window_socket(window_id.as_str()) {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if !self
                    .wait_for_window_socket_connected(window_id.as_str(), remaining)
                    .await
                {
                    break;
                }
            }

            let settle_ms = if attempt == 1 { 50 } else { 200 };
            tokio::time::sleep(Duration::from_millis(settle_ms)).await;

            match self
                .send_message_and_get_result(
                    window_id.clone(),
                    "bing",
                    "server_action",
                    serde_json::Value::Null,
                    "text/plain",
                    None,
                    None,
                    Some(3000),
                )
                .await
            {
                Ok(_) => {
                    if browser_socket_diagnostics_enabled() {}
                    self.mark_session_ready(window_id.as_str());
                    if is_recovery {
                    } else {
                    }
                    return;
                }
                Err(error) => {
                    if browser_socket_diagnostics_enabled() {}
                    let retry_index = usize::try_from(attempt.saturating_sub(1))
                        .unwrap_or(usize::MAX)
                        .min(STARTUP_RETRY_BACKOFF_MS.len().saturating_sub(1));
                    let retry_delay_ms = STARTUP_RETRY_BACKOFF_MS[retry_index];
                    if let Some(mut sessions) =
                        self.window_sessions.try_lock_for(Duration::from_secs(2))
                    {
                        if let Some(session) = sessions.get_mut(window_id.as_str()) {
                            session.ready = false;
                            session.lifecycle = TransportLifecycle::Recovering;
                            session.retry_count = attempt;
                            session.failure_phase = Some("ready_ping".into());
                            session.last_error = Some(format!("{error}"));
                        }
                    }
                    if Self::is_transient_websocket_error(&error) {
                        self.mark_window_socket_disconnected_for_instance(
                            window_id.as_str(),
                            socket_instance.as_str(),
                        );
                    }
                    tokio::time::sleep(Duration::from_millis(retry_delay_ms)).await;
                }
            }
        }

        if let Some(mut sessions) = self.window_sessions.try_lock_for(Duration::from_secs(2)) {
            if let Some(session) = sessions.get_mut(window_id.as_str()) {
                session.ready = false;
                session.lifecycle = TransportLifecycle::Failed;
                session.failure_phase = Some("ready_ping".into());
                if session.last_error.is_none() {
                    session.last_error = Some("registration handshake did not complete".into());
                }
            }
        }
    }

    /// Wait for the page to re-register its automation WebSocket after navigation.
    pub async fn wait_for_connected_window_socket(
        &self,
        identifier: &str,
        timeout: Duration,
    ) -> bool {
        self.wait_for_session_ready(identifier, timeout).await
    }

    /// Wait until a primary window transport is connected, without waiting for its handshake.
    async fn wait_for_window_socket_connected(&self, identifier: &str, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        let notifier = {
            let mut events = self.window_events.lock();
            events
                .entry(identifier.to_owned())
                .or_insert_with(|| Arc::new(Notify::new()))
                .clone()
        };

        loop {
            let notified = notifier.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            if self.has_connected_window_socket(identifier) {
                return true;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return false;
            }
        }
    }

    /// Wait until the stable window session id has a live transport and passed bing/bong.
    pub async fn wait_for_session_ready(&self, identifier: &str, timeout: Duration) -> bool {
        let deadline = tokio::time::Instant::now() + timeout;
        let notifier = {
            let mut events = self.window_events.lock();
            events
                .entry(identifier.to_owned())
                .or_insert_with(|| Arc::new(Notify::new()))
                .clone()
        };

        loop {
            let notified = notifier.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();

            if self.is_session_ready(identifier) {
                let _generation = match self
                    .window_sessions
                    .try_lock_for(core::time::Duration::new(10, 0))
                {
                    None => 0,
                    Some(sessions) => sessions.get(identifier).map(|s| s.generation).unwrap_or(0),
                };
                return true;
            }

            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                break;
            }
        }
        false
    }

    /// Build a stable, structured-in-text error for APIs that cannot carry the diagnostics type.
    pub fn transport_unavailable_message(&self, identifier: &str) -> String {
        let diagnostic = self.transport_diagnostics(identifier);
        format!(
            "automation transport unavailable: lifecycle={:?}, generation={}, retries={}, phase={}, error={}",
            diagnostic.lifecycle,
            diagnostic.generation,
            diagnostic.retry_count,
            diagnostic.failure_phase.unwrap_or_else(|| "unknown".into()),
            diagnostic.last_error.unwrap_or_else(|| "unknown".into()),
        )
    }

    /// Only errors classified at a transport boundary can trigger recovery.
    /// Generic messages may contain page data or describe an uncertain action.
    pub fn is_transient_websocket_error(error: &ProductOSError) -> bool {
        Self::transient_websocket_reason(error).is_some()
    }

    pub(crate) fn transient_websocket_reason(error: &ProductOSError) -> Option<&'static str> {
        match error {
            ProductOSError::Io(_) => Some("transport_interrupted"),
            ProductOSError::Timeout(_) => Some("transport_deadline"),
            ProductOSError::NotFound(_) => Some("socket_unavailable"),
            _ => None,
        }
    }

    pub fn get_visible_window_socket(&self) -> Result<Option<String>, ProductOSError> {
        match self
            .visible_window_socket
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock visible window socket",
            ))),
            Some(visible_window_socket_locked) => Ok(visible_window_socket_locked.to_owned()),
        }
    }

    /// All automation window ids that have registered a session (includes target=_blank tabs).
    pub fn list_registered_window_ids(&self) -> Vec<String> {
        match self
            .window_sessions
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Vec::new(),
            Some(sessions) => sessions.keys().cloned().collect(),
        }
    }

    #[allow(dead_code)]
    pub async fn send_message_to_visible_window_socket(
        &self,
        instruction_type: &str,
        instruction_kind: &str,
        data: serde_json::Value,
        content_type: &str,
        related_identifier: Option<String>,
        next_identifier: Option<String>,
    ) -> Result<String, ProductOSError> {
        match self.get_visible_window_socket() {
            Err(e) => Err(e),
            Ok(visible_window_socket) => match visible_window_socket {
                None => Err(ProductOSError::GenericError(String::from(
                    "No visible window socket at present",
                ))),
                Some(visible_window_socket) => {
                    self.send_message_to_window_socket(
                        visible_window_socket,
                        instruction_type,
                        instruction_kind,
                        data,
                        content_type,
                        related_identifier,
                        next_identifier,
                    )
                    .await
                }
            },
        }
    }

    pub async fn send_message_to_window_socket(
        &self,
        window_identifier: String,
        instruction_type: &str,
        instruction_kind: &str,
        data: serde_json::Value,
        content_type: &str,
        related_identifier: Option<String>,
        next_identifier: Option<String>,
    ) -> Result<String, ProductOSError> {
        let identifier =
            RandomGenerator::get_random_string_one_time(8, &mut None::<product_os_random::RNG>);

        let outward_message_count = match self
            .outward_message_counters
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => {
                return Err(ProductOSError::GenericError(String::from(
                    "Failed to lock outward_message_counters",
                )))
            }
            Some(mut outward_message_counters_locked) => {
                let counter = outward_message_counters_locked
                    .entry(window_identifier.clone())
                    .or_insert_with(|| 0);
                *counter += 1;
                *counter
            }
        };

        let socket_instance_identifier = match self
            .window_socket_instance_identifiers
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => {
                return Err(ProductOSError::GenericError(String::from(
                    "Failed to lock window_socket_instance_identifiers",
                )))
            }
            Some(window_socket_instance_identifiers_locked) => {
                match window_socket_instance_identifiers_locked.get(window_identifier.as_str()) {
                    None => {
                        return Err(ProductOSError::GenericError(format!(
                            "Failed to get window_socket_instance_identifier for window: {:?}",
                            window_identifier.as_str()
                        )))
                    }
                    Some(socket_instance_identifier) => socket_instance_identifier.to_owned(),
                }
            }
        };

        let instruction_label = instruction_type.to_string();
        let (instruction_type, instruction_kind) = self
            .protocol_mask
            .mask_payload_fields(instruction_type, instruction_kind);

        let payload = SocketPayload {
            instruction_identifier: identifier.to_owned(),
            instruction_type,
            instruction_kind,
            next_identifier: next_identifier.to_owned(),
            related_identifier: related_identifier.to_owned(),
            window_id: window_identifier.to_owned(),
            socket_instance: socket_instance_identifier.to_owned(),
            data,
            content_type: content_type.to_owned(),
            origin: self.origin_identifier.to_owned(),
            source: String::from("server"),
            message_count: outward_message_count,
            protocol_version: Some(AUTOMATION_PROTOCOL_VERSION),
            capabilities: AUTOMATION_PROTOCOL_CAPABILITIES
                .iter()
                .map(|capability| (*capability).to_string())
                .collect(),
        };

        log_automation_ws("server->page", &payload);

        match serde_json::to_string(&payload) {
            Ok(payload_string) => {
                let reconnect_deadline = Instant::now() + Duration::from_secs(25);

                loop {
                    if Instant::now() >= reconnect_deadline {
                        return Err(ProductOSError::Timeout(format!(
                            "Timed out sending {instruction_label} to window {window_identifier} after navigation reconnect wait"
                        )));
                    }

                    if !self.has_connected_window_socket(window_identifier.as_str()) {
                        let remaining =
                            reconnect_deadline.saturating_duration_since(Instant::now());
                        if !self
                            .wait_for_connected_window_socket(window_identifier.as_str(), remaining)
                            .await
                        {
                            continue;
                        }
                    }

                    let message = Message::Text(payload_string.as_str().into());

                    let send_tx = match self
                        .window_sockets
                        .try_lock_for(core::time::Duration::new(10, 0))
                    {
                        None => Err(ProductOSError::Timeout(String::from(
                            "Failed to lock window_sockets",
                        ))),
                        Some(window_sockets_locked) => {
                            match window_sockets_locked.get(window_identifier.as_str()) {
                                None => Err(ProductOSError::NotFound(String::from(
                                    "Failed to find window_socket",
                                ))),
                                Some(window_socket) => match window_socket {
                                    None => Err(ProductOSError::NotFound(String::from(
                                        "Failed to find window_socket",
                                    ))),
                                    Some(tx) => Ok(tx.clone()),
                                },
                            }
                        }
                    };

                    let outcome = match send_tx {
                        Err(e) => Err(e),
                        Ok(tx) => match tx.send(message).await {
                            Ok(_) => {
                                if browser_socket_diagnostics_enabled()
                                    && matches!(
                                        instruction_label.as_str(),
                                        "register_window_socket" | "bing" | "get_url"
                                    )
                                {}
                                Ok(identifier.to_owned())
                            }
                            Err(_) => Err(ProductOSError::Io(String::from(
                                "window_socket disconnected",
                            ))),
                        },
                    };

                    match outcome {
                        Ok(result) => return Ok(result),
                        Err(e) if Self::is_transient_websocket_error(&e) => {
                            self.mark_window_socket_disconnected_for_instance(
                                window_identifier.as_str(),
                                socket_instance_identifier.as_str(),
                            );
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
            Err(_) => Err(ProductOSError::GenericError(
                "WebSocket message is not text".into(),
            )),
        }
    }

    pub async fn insert_message_to_queue(
        &self,
        payload: SocketPayload,
    ) -> Result<(serde_json::Value, String), ProductOSError> {
        let diagnostic_instruction = payload.instruction_type.clone();
        let _diagnostic_correlation_id = match &payload.related_identifier {
            Some(value) if !value.is_empty() => value.clone(),
            _ => payload.instruction_identifier.clone(),
        };
        let _inward_message_count = match self
            .inward_message_counters
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => {
                return Err(ProductOSError::GenericError(String::from(
                    "Failed to lock inward_message_counters getting",
                )))
            }
            Some(inward_message_counters_locked) => {
                match inward_message_counters_locked.get(payload.window_id.as_str()) {
                    None => {
                        return Err(ProductOSError::GenericError(String::from(
                            "Window not found getting inward message count",
                        )))
                    }
                    Some(imc) => imc.to_owned(),
                }
            }
        };

        let identifier = match &payload.related_identifier {
            None => payload.instruction_identifier.to_owned(),
            Some(related_identifier) if related_identifier.is_empty() => {
                payload.instruction_identifier.to_owned()
            }
            Some(related_identifier) => related_identifier.to_owned(),
        };

        let window_id = payload.window_id.clone();
        let message_count = payload.message_count;

        if payload.instruction_type == "confirm_url" && self.should_track_url_from_payload(&payload)
        {
            match &payload.data {
                Value::String(url) => self.set_last_window_url(window_id.as_str(), url),
                Value::Object(metadata) => {
                    if let Some(url) = metadata.get("url").and_then(Value::as_str) {
                        self.set_last_window_url(window_id.as_str(), url);
                    }
                    if let Some(title) = metadata.get("title").and_then(Value::as_str) {
                        self.set_last_window_title(window_id.as_str(), title);
                    }
                }
                _ => {}
            }
        }

        let (data, next) = match self.message_store.try_lock_for(Duration::new(10, 0)) {
            None => {
                return Err(ProductOSError::GenericError(String::from(
                    "Failed to lock store",
                )))
            }
            Some(mut store_locked) => {
                self.sweep_expired_messages(&mut store_locked);
                match store_locked.get(identifier.as_str()) {
                    None => {
                        let data = payload.data.clone();
                        let next = match &payload.next_identifier {
                            None => String::new(),
                            Some(s) => s.clone(),
                        };
                        store_locked.insert(
                            identifier,
                            StoredMessage {
                                payload,
                                stored_at: Instant::now(),
                            },
                        );
                        (data, next)
                    }
                    Some(existing_payload) => {
                        if payload.message_count < existing_payload.payload.message_count {
                            let data = payload.data.clone();
                            let next = match &payload.next_identifier {
                                None => String::new(),
                                Some(s) => s.clone(),
                            };
                            store_locked.insert(
                                identifier,
                                StoredMessage {
                                    payload,
                                    stored_at: Instant::now(),
                                },
                            );
                            (data, next)
                        } else {
                            return Err(ProductOSError::GenericError(format!(
                                "Message already exists with identifier: {:?}",
                                identifier
                            )));
                        }
                    }
                }
            }
        };

        if browser_socket_diagnostics_enabled()
            && matches!(diagnostic_instruction.as_str(), "bing" | "bong")
        {}
        self.notify_window_event(window_id.as_str());

        match self
            .inward_message_counters
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to lock inward_message_counters updating",
            ))),
            Some(mut inward_message_counters_locked) => {
                let _ = inward_message_counters_locked.insert(window_id, message_count);
                Ok((data, next))
            }
        }
    }

    pub async fn process_message(
        &self,
        _count: i32,
        message: Message,
        _address: SocketAddr,
    ) -> Result<(serde_json::Value, String), ProductOSError> {
        match message.into_text() {
            Ok(text) => match parse_socket_payload(text.as_str()) {
                Ok(mut payload) => {
                    if payload.origin != self.origin_identifier {
                        Err(ProductOSError::GenericError(String::from(
                            "Invalid origin provided",
                        )))
                    } else {
                        self.protocol_mask.normalize_payload_fields(
                            &mut payload.instruction_type,
                            &mut payload.instruction_kind,
                        );
                        if browser_socket_diagnostics_enabled()
                            && matches!(payload.instruction_type.as_str(), "bing" | "bong")
                        {
                        }
                        if browser_socket_diagnostics_enabled()
                            && payload.instruction_kind == "client_result"
                        {}
                        log_automation_ws("page->server", &payload);
                        match payload.instruction_kind.as_str() {
                            "client_action" => match payload.instruction_type.as_str() {
                                "bing" => {
                                    let window_id = payload.window_id;
                                    let _ = self
                                        .send_message_to_window_socket(
                                            window_id,
                                            "bong",
                                            "server_result",
                                            serde_json::Value::Null,
                                            "text/plain",
                                            None,
                                            None,
                                        )
                                        .await;
                                    Ok((Value::Null, String::new()))
                                }
                                "search" => self.insert_message_to_queue(payload).await,
                                _ => Ok((Value::Null, String::new())),
                            },
                            "client_result" => {
                                if payload.instruction_type == "automation_transport" {
                                    if self.should_track_url_from_payload(&payload) {
                                        if let Some(url) = payload
                                            .data
                                            .get("href")
                                            .and_then(Value::as_str)
                                            .and_then(|raw| url::Url::parse(raw).ok())
                                            .filter(|url| matches!(url.scheme(), "http" | "https"))
                                        {
                                            self.set_last_window_url(
                                                payload.window_id.as_str(),
                                                url.as_str(),
                                            );
                                        }
                                    }
                                    let transport = safe_automation_transport(
                                        payload.data.get("transport").and_then(Value::as_str),
                                    );
                                    let state = safe_automation_transport_state(
                                        payload.data.get("state").and_then(Value::as_str),
                                    );
                                    crate::logging::log_automation_transport(
                                        &self.log_trace,
                                        transport,
                                        state,
                                    );
                                    return Ok((Value::Null, String::new()));
                                }

                                if payload.instruction_type == "page_diagnostic" {
                                    if let Some(observer) = &self.diagnostic_observer {
                                        let kind = payload
                                            .data
                                            .get("kind")
                                            .and_then(Value::as_str)
                                            .unwrap_or("page.diagnostic");
                                        let message =
                                            payload.data.get("message").and_then(Value::as_str);
                                        let url = payload.data.get("url").and_then(Value::as_str);
                                        let details = payload
                                            .data
                                            .get("details")
                                            .cloned()
                                            .unwrap_or(Value::Null);
                                        let (kind, message, url, details) =
                                            sanitize_page_diagnostic(kind, message, url, &details);
                                        observer.record_diagnostic(
                                            self.diagnostic_browser_id.as_str(),
                                            kind.as_str(),
                                            message.as_str(),
                                            url.as_deref(),
                                            details,
                                        );
                                    }
                                    return Ok((Value::Null, String::new()));
                                }

                                if payload.instruction_type == "confirm_url" {
                                    if self.should_track_url_from_payload(&payload) {
                                        if let Value::String(url) = &payload.data {
                                            self.set_last_window_url(
                                                payload.window_id.as_str(),
                                                url.as_str(),
                                            );
                                        } else if let Some(metadata) = payload.data.as_object() {
                                            if let Some(url) =
                                                metadata.get("url").and_then(Value::as_str)
                                            {
                                                self.set_last_window_url(
                                                    payload.window_id.as_str(),
                                                    url,
                                                );
                                            }
                                            if let Some(title) =
                                                metadata.get("title").and_then(Value::as_str)
                                            {
                                                self.set_last_window_title(
                                                    payload.window_id.as_str(),
                                                    title,
                                                );
                                            }
                                        }
                                    }
                                    let proactive = payload
                                        .related_identifier
                                        .as_ref()
                                        .map_or(true, |s| s.is_empty());
                                    if proactive {
                                        return Ok((Value::Null, String::new()));
                                    }
                                }

                                self.insert_message_to_queue(payload).await
                            }
                            "server_action" => Ok((Value::Null, String::new())),
                            "server_result" => Ok((Value::Null, String::new())),
                            _ => Ok((Value::Null, String::new())),
                        }
                    }
                }
                Err(_e) => {
                    if text.trim().is_empty() {
                        return Ok((Value::Null, String::new()));
                    }
                    Ok((Value::Null, String::new()))
                }
            },
            Err(_message) => Err(ProductOSError::GenericError(
                "received non-text websocket message".to_string(),
            )),
        }
    }

    pub async fn get_message(
        &self,
        related_identifier: &str,
    ) -> Result<SocketPayload, ProductOSError> {
        match self.message_store.try_lock_for(Duration::new(10, 0)) {
            None => Err(ProductOSError::GenericError(String::from(
                "Failed to get message store lock",
            ))),
            Some(mut store_locked) => {
                self.sweep_expired_messages(&mut store_locked);
                match store_locked.remove(related_identifier) {
                    None => {
                        let mut result = None;

                        for (_, stored) in store_locked.iter() {
                            if stored.payload.instruction_type.as_str() == "error" {
                                result = Some(stored.payload.instruction_identifier.to_owned());
                                break;
                            }
                        }

                        match result {
                            None => Err(ProductOSError::GenericError(String::from(
                                "No messages yet",
                            ))),
                            Some(instruction_identifier) => {
                                match store_locked.remove(instruction_identifier.as_str()) {
                                    None => Err(ProductOSError::GenericError(String::from(
                                        "No messages yet",
                                    ))),
                                    Some(result) => Ok(result.payload),
                                }
                            }
                        }
                    }
                    Some(result) => Ok(result.payload),
                }
            }
        }
    }

    /// Send one instruction and wait for its result by notification.
    /// The legacy polling interval parameter is retained for source compatibility and ignored.
    pub async fn send_message_and_get_result(
        &self,
        window_identifier: String,
        instruction_type: &str,
        instruction_kind: &str,
        data: Value,
        content_type: &str,
        related_identifier: Option<String>,
        next_identifier: Option<String>,
        _legacy_poll_interval_ms: Option<usize>,
    ) -> Result<SocketPayload, ProductOSError> {
        let _started = Instant::now();
        match self
            .send_message_to_window_socket(
                window_identifier.clone(),
                instruction_type,
                instruction_kind,
                data,
                content_type,
                related_identifier,
                next_identifier,
            )
            .await
        {
            Ok(result_message_id) => {
                if browser_socket_diagnostics_enabled()
                    && matches!(instruction_type, "bing" | "bong")
                {}
                let operation_deadline = Instant::now() + Duration::from_secs(120);
                let mut generation_at_send =
                    self.get_session_generation(window_identifier.as_str());

                while Instant::now() < operation_deadline {
                    match self
                        .wait_for_message_or_window_event(
                            result_message_id.as_str(),
                            window_identifier.as_str(),
                            generation_at_send,
                            operation_deadline,
                        )
                        .await
                    {
                        Ok(WindowWaitEvent::Message(payload)) => {
                            return if payload.instruction_type.as_str() == "error" {
                                Err(ProductOSError::GenericError(format!(
                                    "Error encountered on client: {:?}",
                                    payload.data
                                )))
                            } else {
                                Ok(payload)
                            };
                        }
                        Ok(WindowWaitEvent::SessionChanged) => {
                            // Keep waiting for the already-sent request. Never resend it here:
                            // a disconnect can occur after the page has performed the action.
                            generation_at_send =
                                self.get_session_generation(window_identifier.as_str());
                        }
                        Ok(WindowWaitEvent::Disconnected) => {
                            let remaining =
                                operation_deadline.saturating_duration_since(Instant::now());
                            if remaining.is_zero() {
                                break;
                            }
                            if self
                                .wait_for_session_ready(
                                    window_identifier.as_str(),
                                    remaining.min(Duration::from_secs(30)),
                                )
                                .await
                            {
                                generation_at_send =
                                    self.get_session_generation(window_identifier.as_str());
                            }
                        }
                        Err(_) => break,
                    }
                }
                Err(ProductOSError::GenericError(String::from(
                    "No message found",
                )))
            }
            Err(e) => Err(e),
        }
    }
}

#[async_trait]
impl BrowserHelper for SocketConnectionServer {
    fn set_user_agent(&self, _input_agent: &str) -> Option<String> {
        None
    }

    async fn alter_text_response(
        &self,
        _status: &mut StatusCode,
        headers: &mut HeaderMap,
        _contents: &mut String,
        request_data: &RequestData,
    ) -> Result<(), ()> {
        let uri = request_data.uri.to_string();

        let stored_request_headers = match self
            .request_headers_store
            .try_lock_for(Duration::from_secs(10))
        {
            None => false,
            Some(request_headers_store) => request_headers_store.contains_key(uri.as_str()),
        };

        if stored_request_headers {
            match self
                .response_headers_store
                .try_lock_for(Duration::from_secs(10))
            {
                None => {}
                Some(mut response_headers_store) => {
                    response_headers_store.insert(uri.to_string(), headers.clone());
                }
            }
        }

        Ok(())
    }

    async fn alter_raw_response(
        &self,
        _status: &mut StatusCode,
        _headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
        _request_data: &RequestData,
    ) -> Result<(), ()> {
        Ok(())
    }

    async fn alter_request(
        &self,
        uri: &mut String,
        _method: &mut Method,
        headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
    ) -> Result<(), ()> {
        match self
            .remove_headers_on_url_match
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => (),
            Some(remove_headers_locked) => {
                for (_, (matcher, remove_headers)) in remove_headers_locked.iter() {
                    match matcher.find(uri.as_str()) {
                        None => {}
                        Some(_) => {
                            for header in remove_headers.iter() {
                                let _ = headers.remove(header.as_str());
                            }
                        }
                    }
                }
            }
        }

        match self
            .add_headers_on_url_match
            .try_lock_for(core::time::Duration::new(10, 0))
        {
            None => (),
            Some(add_headers_locked) => {
                for (_, (matcher, add_headers)) in add_headers_locked.iter() {
                    match matcher.find(uri.as_str()) {
                        None => {}
                        Some(_) => {
                            for (header, value) in add_headers.iter() {
                                let _ = headers.insert(
                                    HeaderName::from_bytes(header.as_bytes()).unwrap(),
                                    HeaderValue::from_str(value.to_owned().as_str()).unwrap(),
                                );
                            }
                        }
                    }
                }
            }
        }
        let document_fetch = match headers.get("sec-fetch-dest") {
            None => true,
            Some(result) => match result.to_str() {
                Ok(dest) => dest == "document",
                Err(_) => false,
            },
        };

        if document_fetch {
            match self
                .request_headers_store
                .try_lock_for(Duration::from_secs(10))
            {
                None => {}
                Some(mut request_headers_store) => {
                    request_headers_store.insert(uri.to_string(), headers.to_owned());
                }
            }

            /*
            let mut headers_mapping = Vec::new();
            for (name, value) in headers.iter() {
                let val = match value.to_str() {
                    Ok(v) => v,
                    Err(_) => ""
                };
                headers_mapping.push(Value::Array(vec![Value::String(name.to_string()), Value::String(val.to_string())]));
            }
            let headers_mapping_value = Value::Array(headers_mapping);

            let mut headers_json_map = serde_json::Map::new();
            headers_json_map.insert(String::from("uri"), Value::String(String::from(uri.to_owned())));
            headers_json_map.insert(String::from("headers_array"), headers_mapping_value);
            let headers_json = Value::Object(headers_json_map);

            self.send_message_to_visible_window_socket("request_headers", headers_json, "application/json").await;
            */
        }

        let iframe_fetch = match headers.get("sec-fetch-dest") {
            None => true,
            Some(result) => match result.to_str() {
                Ok(dest) => dest == "iframe",
                Err(_) => false,
            },
        };

        if iframe_fetch {
            match self
                .request_headers_store
                .try_lock_for(Duration::from_secs(10))
            {
                None => {}
                Some(mut request_headers_store) => {
                    request_headers_store.insert(uri.to_string(), headers.to_owned());
                }
            }
        }

        Ok(())
    }

    async fn bypass_request(
        &self,
        _uri: &mut String,
        _method: &mut Method,
        _headers: &mut HeaderMap,
        _body: &mut Vec<u8>,
    ) -> Result<Option<BeforeResult>, ()> {
        Ok(None)
    }
}

#[cfg(test)]
mod automation_ws_preview_tests {
    use super::*;
    use crate::helper::BrowserNetworkObserver;
    use serde_json::json;

    #[derive(Default)]
    struct TestDiagnosticObserver {
        events: Mutex<Vec<(String, String, String, Option<String>, Value)>>,
    }

    impl BrowserNetworkObserver for TestDiagnosticObserver {
        fn record_http(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: Vec<(String, String)>,
            _: Vec<u8>,
            _: u16,
            _: Vec<(String, String)>,
            _: Vec<u8>,
        ) {
        }
        fn record_websocket(&self, _: &str, _: &str, _: &str, _: &str, _: Vec<u8>) {}
        fn record_diagnostic(
            &self,
            browser_id: &str,
            kind: &str,
            message: &str,
            url: Option<&str>,
            details: Value,
        ) {
            self.events.lock().push((
                browser_id.into(),
                kind.into(),
                message.into(),
                url.map(str::to_owned),
                details,
            ));
        }
    }

    #[test]
    fn automation_ws_redacts_type_text() {
        let payload = SocketPayload {
            instruction_identifier: "id".into(),
            instruction_type: "type_text".into(),
            instruction_kind: "action".into(),
            next_identifier: None,
            related_identifier: None,
            window_id: "w1".into(),
            socket_instance: "s1".into(),
            data: json!({ "text": "super-secret-password" }),
            content_type: "application/json".into(),
            origin: "page".into(),
            source: "page".into(),
            message_count: 1,
            protocol_version: None,
            capabilities: Vec::new(),
        };
        assert_eq!(automation_ws_data_preview(&payload), "<redacted>");
    }

    #[test]
    fn automation_transport_preview_keeps_only_allowlisted_state_fields() {
        let payload = SocketPayload {
            instruction_identifier: "id".into(),
            instruction_type: "automation_transport".into(),
            instruction_kind: "client_result".into(),
            next_identifier: None,
            related_identifier: None,
            window_id: "w1".into(),
            socket_instance: "s1".into(),
            data: json!({
                "transport": "shared_worker",
                "state": "worker_active_socket_pending",
                "bridge": true,
                "worker_socket": false,
                "page_text": "must not be logged"
            }),
            content_type: "application/json".into(),
            origin: "page".into(),
            source: "page".into(),
            message_count: 1,
            protocol_version: None,
            capabilities: Vec::new(),
        };

        let preview = automation_ws_data_preview(&payload);
        assert_eq!(
            preview,
            "transport=shared_worker, state=worker_active_socket_pending, bridge=true, worker_socket=false"
        );
        assert!(!preview.contains("must not be logged"));
    }

    #[test]
    fn automation_transport_preview_rejects_unrecognized_values() {
        assert_eq!(safe_automation_transport_state(None), "established");
        assert_eq!(
            safe_automation_transport(Some("private page text")),
            "unknown"
        );
        assert_eq!(
            safe_automation_transport_state(Some("login email private@example.test")),
            "unknown"
        );
    }

    #[test]
    fn socket_payload_defaults_missing_data_to_null() {
        let raw = r#"{
            "origin":"test",
            "source":"client",
            "instruction_identifier":"abc",
            "instruction_type":"eval_result",
            "instruction_kind":"client_result",
            "window_id":"w1",
            "socket_instance":"s1",
            "content_type":"application/json",
            "message_count":1
        }"#;
        let payload: SocketPayload = serde_json::from_str(raw).expect("parse");
        assert!(payload.data.is_null());
    }

    #[test]
    fn socket_payload_accepts_legacy_confirmation_without_socket_instance_or_origin() {
        let raw = r#"{
            "source":"client",
            "instruction_identifier":"abc",
            "instruction_type":"confirm_window_socket",
            "instruction_kind":"client_result",
            "window_id":"w1",
            "data":{"window_id":"w1","transport":"primary"},
            "content_type":"application/json",
            "message_count":1
        }"#;
        let payload: SocketPayload = serde_json::from_str(raw).expect("parse legacy confirmation");
        assert_eq!(payload.instruction_type, "confirm_window_socket");
        assert!(payload.socket_instance.is_empty());
        assert!(payload.origin.is_empty());
    }

    #[test]
    fn disconnected_primary_transport_enters_recovering_state() {
        let observer = Arc::new(TestDiagnosticObserver::default());
        let server = SocketConnectionServer::new_with_diagnostic_observer(
            Some("origin".into()),
            false,
            "client-1".into(),
            Some(observer.clone()),
        );
        server.window_sockets.lock().insert("w1".into(), None);
        server.window_sessions.lock().insert(
            "w1".into(),
            WindowSession {
                generation: 1,
                ready: true,
                socket_instance: Some("s1".into()),
                lifecycle: TransportLifecycle::Ready,
                retry_count: 0,
                failure_phase: None,
                last_error: None,
                protocol_version: 0,
                capabilities: Vec::new(),
            },
        );

        server.mark_window_socket_disconnected("w1");
        let diagnostic = server.transport_diagnostics("w1");
        assert_eq!(diagnostic.lifecycle, TransportLifecycle::Recovering);
        assert!(!server.is_session_ready("w1"));
        let events = observer.events.lock();
        assert!(events.iter().any(|event| {
            event.1 == "automation.transport_disconnected" && event.4["windowId"] == "w1"
        }));
    }

    #[test]
    fn late_navigation_invalidation_does_not_clear_replacement_transport_readiness() {
        let server = SocketConnectionServer::new(Some("origin".into()), false);
        server.window_sessions.lock().insert(
            "w1".into(),
            WindowSession {
                generation: 2,
                ready: true,
                socket_instance: Some("replacement".into()),
                lifecycle: TransportLifecycle::Ready,
                retry_count: 0,
                failure_phase: None,
                last_error: None,
                protocol_version: AUTOMATION_PROTOCOL_VERSION,
                capabilities: Vec::new(),
            },
        );

        assert!(!server.invalidate_session_ready_if_generation("w1", 1));
        assert!(server
            .window_sessions
            .lock()
            .get("w1")
            .is_some_and(|session| session.ready));
        assert!(server.invalidate_session_ready_if_generation("w1", 2));
        assert!(!server
            .window_sessions
            .lock()
            .get("w1")
            .is_some_and(|session| session.ready));
    }

    #[test]
    fn missing_transport_has_structured_failure_diagnostics() {
        let server = SocketConnectionServer::new(Some("origin".into()), false);
        let diagnostic = server.transport_diagnostics("missing");
        assert_eq!(diagnostic.lifecycle, TransportLifecycle::Failed);
        assert_eq!(diagnostic.failure_phase.as_deref(), Some("registration"));
        assert!(server
            .transport_unavailable_message("missing")
            .contains("automation transport unavailable"));
    }

    #[tokio::test]
    async fn websocket_registration_waits_for_the_first_visible_window_id() {
        let server = Arc::new(SocketConnectionServer::new(Some("origin".into()), false));
        let waiting_server = Arc::clone(&server);
        let wait = tokio::spawn(async move {
            waiting_server
                .wait_for_visible_window_socket(Duration::from_secs(1))
                .await
        });

        tokio::time::sleep(Duration::from_millis(20)).await;
        server.set_visible_window_socket("first-tab").unwrap();
        assert_eq!(wait.await.unwrap().as_deref(), Some("first-tab"));
    }

    #[tokio::test]
    async fn websocket_registration_stops_waiting_when_no_window_appears() {
        let server = SocketConnectionServer::new(Some("origin".into()), false);
        assert!(server
            .wait_for_visible_window_socket(Duration::from_millis(10))
            .await
            .is_none());
    }

    #[tokio::test]
    async fn correlated_page_bong_wakes_and_completes_readiness_waiter() {
        let server = Arc::new(SocketConnectionServer::new(Some("origin".into()), false));
        let (socket_tx, _socket_rx) = mpsc::channel(1);
        server
            .window_sockets
            .lock()
            .insert("w1".into(), Some(socket_tx));
        server.window_sessions.lock().insert(
            "w1".into(),
            WindowSession {
                generation: 1,
                lifecycle: TransportLifecycle::Registered,
                ..WindowSession::default()
            },
        );
        server.inward_message_counters.lock().insert("w1".into(), 0);

        let waiting_server = Arc::clone(&server);
        let waiter = tokio::spawn(async move {
            waiting_server
                .wait_for_message_or_window_event(
                    "request-1",
                    "w1",
                    1,
                    Instant::now() + Duration::from_secs(1),
                )
                .await
        });
        tokio::time::sleep(Duration::from_millis(10)).await;

        server
            .insert_message_to_queue(SocketPayload {
                instruction_identifier: "response-1".into(),
                instruction_type: "bong".into(),
                instruction_kind: "client_result".into(),
                next_identifier: None,
                related_identifier: Some("request-1".into()),
                window_id: "w1".into(),
                socket_instance: "s1".into(),
                data: Value::Null,
                content_type: "text/plain".into(),
                origin: "origin".into(),
                source: "page".into(),
                message_count: 1,
                protocol_version: None,
                capabilities: Vec::new(),
            })
            .await
            .expect("store correlated page response");

        match waiter.await.expect("waiter task") {
            Ok(WindowWaitEvent::Message(payload)) => {
                assert_eq!(payload.instruction_type, "bong");
                assert_eq!(payload.related_identifier.as_deref(), Some("request-1"));
            }
            Ok(WindowWaitEvent::SessionChanged) => panic!("unexpected session generation change"),
            Ok(WindowWaitEvent::Disconnected) => panic!("unexpected socket disconnect"),
            Err(error) => panic!("waiter returned an error: {error:?}"),
        }
    }

    #[test]
    fn protocol_handshake_intersects_capabilities_and_keeps_legacy_pages_compatible() {
        let server = SocketConnectionServer::new(Some("origin".into()), false);
        server
            .window_sessions
            .lock()
            .insert("w1".into(), WindowSession::default());

        server.record_negotiated_protocol(
            "w1",
            Some(7),
            &["page_diagnostics".into(), "unknown_future_feature".into()],
        );
        let diagnostic = server.transport_diagnostics("w1");
        assert_eq!(diagnostic.protocol_version, AUTOMATION_PROTOCOL_VERSION);
        assert_eq!(diagnostic.capabilities, vec!["page_diagnostics"]);

        server.record_negotiated_protocol("w1", None, &[]);
        let legacy = server.transport_diagnostics("w1");
        assert_eq!(legacy.protocol_version, 0);
        assert!(legacy.capabilities.is_empty());
    }

    #[tokio::test]
    async fn page_diagnostic_is_forwarded_to_browser_observer() {
        let observer = Arc::new(TestDiagnosticObserver::default());
        let server = SocketConnectionServer::new_with_diagnostic_observer(
            Some("origin".into()),
            false,
            "client-1".into(),
            Some(observer.clone()),
        );
        let payload = SocketPayload {
            instruction_identifier: "diag-1".into(),
            instruction_type: "page_diagnostic".into(),
            instruction_kind: "client_result".into(),
            next_identifier: None,
            related_identifier: None,
            window_id: "w1".into(),
            socket_instance: "s1".into(),
            data: json!({"kind":"page.runtime_error","message":"boom","url":"https://example.test","details":{"token":"redacted-upstream"}}),
            content_type: "application/json".into(),
            origin: "origin".into(),
            source: "client".into(),
            message_count: 1,
            protocol_version: Some(1),
            capabilities: vec!["page_diagnostics".into()],
        };
        let message = Message::Text(serde_json::to_string(&payload).unwrap().into());
        server
            .process_message(1, message, "127.0.0.1:1".parse().unwrap())
            .await
            .unwrap();
        let events = observer.events.lock();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, "client-1");
        assert_eq!(events[0].1, "page.runtime_error");
        assert_eq!(events[0].2, "page.runtime_error");
        assert_eq!(events[0].3.as_deref(), Some("https://example.test"));
        assert_eq!(events[0].4, json!({}));
    }

    #[tokio::test]
    async fn automation_transport_report_updates_live_url_for_bootstrap_readiness() {
        let server = SocketConnectionServer::new(Some("origin".into()), false);
        let (tx, _rx) = mpsc::channel(1);
        server.window_sockets.lock().insert("w1".into(), Some(tx));
        let payload = SocketPayload {
            instruction_identifier: "transport-1".into(),
            instruction_type: "automation_transport".into(),
            instruction_kind: "client_result".into(),
            next_identifier: None,
            related_identifier: None,
            window_id: "w1".into(),
            socket_instance: "s1".into(),
            data: json!({
                "transport":"document",
                "href":"https://bootstrap.local/opaque-route/"
            }),
            content_type: "application/json".into(),
            origin: "origin".into(),
            source: "client".into(),
            message_count: 1,
            protocol_version: Some(1),
            capabilities: vec!["page_diagnostics".into()],
        };

        server
            .process_message(
                1,
                Message::Text(serde_json::to_string(&payload).unwrap().into()),
                "127.0.0.1:1".parse().unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(
            server.get_last_window_url("w1").as_deref(),
            Some("https://bootstrap.local/opaque-route/")
        );
    }

    #[test]
    fn page_diagnostic_sanitizer_drops_sensitive_text_and_url_components() {
        let (kind, message, origin, details) = sanitize_page_diagnostic(
            "page.runtime_error",
            Some("SyntaxError: Invalid or unexpected token"),
            Some("https://example.test/account/user?token=secret#private"),
            &json!({
                "line": 12,
                "column": 7,
                "source": "https://example.test/assets/app.js?session=secret",
                "password": "do-not-store"
            }),
        );
        assert_eq!(kind, "page.runtime_error");
        assert_eq!(message, "page.runtime_error");
        assert_eq!(origin.as_deref(), Some("https://example.test"));
        assert_eq!(
            details,
            json!({
                "line":12,
                "column":7,
                "sourceOrigin":"https://example.test",
                "errorName":"SyntaxError",
                "errorCategory":"invalid_or_unexpected_token"
            })
        );

        let (_, message, _, details) = sanitize_page_diagnostic(
            "page.console_error",
            Some("user typed secret"),
            Some("https://example.test/"),
            &json!({"text":"user typed secret"}),
        );
        assert_eq!(message, "page.console_error");
        assert_eq!(details, Value::Null);

        let (kind, message, _, details) = sanitize_page_diagnostic(
            "page.websocket_close",
            Some("secret text"),
            Some("https://example.test/path?session=private"),
            &json!({"code":1006,"wasClean":false,"reason":"secret text"}),
        );
        assert_eq!(kind, "page.websocket_close");
        assert_eq!(message, "page.websocket_close");
        assert_eq!(details, json!({"code":1006,"wasClean":false}));

        let (_, _, _, details) = sanitize_page_diagnostic(
            "page.csp_violation",
            None,
            None,
            &json!({"effectiveDirective":"script-src secret-value"}),
        );
        assert_eq!(details, Value::Null);
        let (_, _, _, details) = sanitize_page_diagnostic(
            "page.csp_violation",
            None,
            None,
            &json!({"effectiveDirective":"script-src"}),
        );
        assert_eq!(details, json!({"directive":"script-src"}));
    }

    #[tokio::test]
    async fn post_registration_messages_still_require_the_expected_origin() {
        let server = SocketConnectionServer::new(Some("expected-origin".into()), false);
        let raw = r#"{
            "source":"client",
            "instruction_identifier":"legacy-frame",
            "instruction_type":"page_diagnostic",
            "instruction_kind":"client_result",
            "window_id":"w1",
            "socket_instance":"s1",
            "data":{},
            "content_type":"application/json",
            "message_count":1
        }"#;

        let result = server
            .process_message(1, Message::Text(raw.into()), "127.0.0.1:1".parse().unwrap())
            .await;

        assert!(matches!(
            result,
            Err(ProductOSError::GenericError(message)) if message == "Invalid origin provided"
        ));
    }
}
