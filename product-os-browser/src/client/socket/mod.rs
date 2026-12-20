//! WebSocket-backed [`BrowserClient`] implementation.
//!
//! Implementation is split across `inherent.rs` (private helpers) and `browser_client.rs`
//! (single `BrowserClient` trait impl with section markers). Rust allows only one trait impl
//! per type, so the trait body is not split across files.

use crate::actor::{Behaviour, BehaviourKind};
use crate::automation_navigation::window_id_url_embedding_allowed;
use crate::cache::CachedContent;
use crate::client::{
    BrowserClient, BrowserClientStatus, BrowserWindowStatus, ResultFormat, SearchKind,
    WindowLastRequest, WindowSelect,
};
use crate::config::{NetworkProxy, VPN};
use crate::element::{Element, ElementSearchQuery};
use crate::engine::{BrowserEngine, EngineProcess};
use crate::logging;
use crate::request::Request;
use crate::response::{ResponseContent, SearchResultFormat};
use crate::socket_connection_server::{
    socket_server_handler, SocketConnectionServer, SocketPayload,
};
use crate::BrowserHelper;
use async_trait::async_trait;
use parking_lot::Mutex;
use product_os_log_trace::LogTrace;
use product_os_random::{RandomGenerator, RNG};
use product_os_request::Method;
use product_os_server::ProductOSServer;
use product_os_utilities::ProductOSError;
use regex::Regex;
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt::Debug;
use std::ops::Deref;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;
use url::Url;

/// Page-side capture deadline in the configured `screenshot_helper.js` asset (`___CAPTURE_SCREENSHOT_TIMEOUT_MS`).
/// Rust poll adds slack for WS round-trip and a slow getDisplayMedia capture.
const SCREENSHOT_PAGE_CAPTURE_TIMEOUT_MS: u64 = 25_000;
const SCREENSHOT_WS_POLL_SLACK_MS: u64 = 65_000;
const SCREENSHOT_WS_POLL_TIMEOUT_SECS: u64 =
    (SCREENSHOT_PAGE_CAPTURE_TIMEOUT_MS + SCREENSHOT_WS_POLL_SLACK_MS) / 1000;

/// Read-only page snapshots are cheap and safe to resend on the newly registered document.
/// Waiting for the old instruction id can only time out when navigation destroyed its page port.
pub(crate) fn instruction_retries_after_session_recovery(instruction_type: &str) -> bool {
    instruction_type == "page_snapshot"
}

/// WebSocket result poll deadline (seconds) for automation instructions.
pub(crate) fn ws_poll_timeout_secs(instruction_type: &str) -> u64 {
    match instruction_type {
        "screenshot" => SCREENSHOT_WS_POLL_TIMEOUT_SECS,
        "page_snapshot" => 45,
        // Clicks often initiate navigation and may lose their page socket before the
        // helper can acknowledge them. Bound that ambiguity well below the gateway's
        // 90-second control request deadline; the controller can recover the new view
        // independently and must not retry the click automatically.
        "click" => 30,
        // Typed page actions are sent on the wire as `action` (including coordinate
        // pointer clicks). Keep their acknowledgement wait below the gateway's
        // 90-second request deadline so a missing page response becomes a worker
        // timeout with an explicit uncertain outcome instead of a gateway 502.
        "action" => 75,
        _ => 120,
    }
}

pub struct BoundingBoxPosition {
    _top: f64,
    _bottom: f64,
    _left: f64,
    _right: f64,

    _width: f64,
    _height: f64,

    x: f64,
    y: f64,
}

pub struct SocketClient {
    client_id: String,
    socket_server: Option<Arc<SocketConnectionServer>>,

    windows: Arc<Mutex<Vec<String>>>,
    active_window: Arc<Mutex<Option<String>>>,

    config: crate::config::Browser,

    proxy_config: Option<NetworkProxy>,

    browser_status: Arc<Mutex<BrowserClientStatus>>,
    window_statuses: Arc<Mutex<BTreeMap<String, BrowserWindowStatus>>>,
    last_request: Arc<Mutex<BTreeMap<String, WindowLastRequest>>>,
    cached_content: Arc<Mutex<BTreeMap<String, CachedContent>>>,

    engine: Option<Arc<BrowserEngine>>,
    helpers: Arc<Mutex<Vec<Arc<dyn crate::helper::BrowserHelper>>>>,
    diagnostic_observer: Option<Arc<dyn crate::helper::BrowserNetworkObserver>>,
    /// Port of the per-client automation HTTPS/WebSocket listener, when started.
    automation_ws_port: Option<u16>,
    local_file_registry: crate::local_file_registry::LocalFileRegistry,
    log_trace: LogTrace,
}

impl Debug for SocketClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SocketClient")
            .field("window_statuses", &self.window_statuses)
            .field("last_request", &self.last_request)
            .field("automation_ws_port", &self.automation_ws_port)
            .finish()
    }
}

fn normalized_nav_path(path: &str) -> String {
    let path = if path.is_empty() { "/" } else { path };
    if path.len() > 1 && path.ends_with('/') {
        path[..path.len() - 1].to_string()
    } else {
        path.to_string()
    }
}

fn navigation_query_pairs(url: &Url) -> Vec<(String, String)> {
    let mut pairs: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| !k.eq_ignore_ascii_case("WindowID"))
        .map(|(k, v)| (k.into_owned().to_ascii_lowercase(), v.into_owned()))
        .collect();
    pairs.sort();
    pairs
}

fn append_window_id_query_if_allowed(url: &mut Url, browser_window_id: &str) {
    if !window_id_url_embedding_allowed(url.host_str()) {
        return;
    }
    let mut query = match url.query() {
        None => String::new(),
        Some(q) => q.to_string(),
    };
    if !query.is_empty() {
        query.push('&');
    }
    query.push_str("WindowID=");
    query.push_str(browser_window_id);
    url.set_query(Some(query.as_str()));
}

/// True when a `goto` would reload the same document (ignoring `WindowID` tracking param).
fn urls_match_for_navigation(target: &Url, current: &Url) -> bool {
    if target.scheme() != current.scheme() {
        return false;
    }
    match (target.host_str(), current.host_str()) {
        (Some(t), Some(c)) if t.eq_ignore_ascii_case(c) => {}
        _ => return false,
    }
    if target.port_or_known_default() != current.port_or_known_default() {
        return false;
    }
    if normalized_nav_path(target.path()) != normalized_nav_path(current.path()) {
        return false;
    }
    navigation_query_pairs(target) == navigation_query_pairs(current)
}

include!("inherent.rs");
include!("browser_client.rs");

#[cfg(test)]
mod routing_tests {
    use super::*;
    use url::Url;

    #[tokio::test]
    async fn session_wait_reports_lookup_and_missing_server_before_any_deadline() {
        use crate::client::BrowserClient;
        use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};

        struct Capture(std::sync::Mutex<Vec<(&'static str, &'static str)>>);
        impl EventHook for Capture {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                let reason = event
                    .fields
                    .iter()
                    .find_map(|field| match field.value {
                        FieldValue::Code(value) if field.key == "reason" => Some(value),
                        _ => None,
                    })
                    .unwrap();
                for field in event.fields {
                    if let FieldValue::Explanation(value) = field.value {
                        assert!(!value.as_str().contains("PRIVATE"));
                    }
                }
                self.0
                    .lock()
                    .unwrap()
                    .push((event.descriptor.code.as_str(), reason));
                Ok(())
            }
        }
        let capture = Box::leak(Box::new(Capture(std::sync::Mutex::new(Vec::new()))));
        let client = SocketClient::new_with_local_file_registry_and_log_trace(
            crate::config::Browser::default(),
            None,
            None,
            Arc::new(Mutex::new(Vec::new())),
            None,
            crate::local_file_registry::LocalFileRegistry::default(),
            LogTrace::from_static(capture),
        );
        assert!(!client.wait_for_window_socket(&WindowSelect::Visible, Duration::ZERO).await);
        assert!(!client
            .wait_for_window_socket(&WindowSelect::Id("PRIVATE_WINDOW".into()), Duration::ZERO)
            .await);
        let records = capture.0.lock().unwrap();
        assert_eq!(&*records, &[
            ("product_os.browser.initialization.failed", "window_lookup_failed"),
            ("product_os.browser.initialization.failed", "missing_server"),
        ]);
    }

    #[test]
    fn urls_match_for_navigation_ignores_window_id() {
        let target = Url::parse("https://example.com/path?foo=1").unwrap();
        let current = Url::parse("https://example.com/path?foo=1&WindowID=abc").unwrap();
        assert!(urls_match_for_navigation(&target, &current));
    }

    #[test]
    fn urls_match_for_navigation_detects_path_change() {
        let target = Url::parse("https://example.com/a").unwrap();
        let current = Url::parse("https://example.com/b").unwrap();
        assert!(!urls_match_for_navigation(&target, &current));
    }

    #[test]
    fn page_snapshot_retries_after_transport_recovery() {
        assert!(instruction_retries_after_session_recovery("page_snapshot"));
        assert!(!instruction_retries_after_session_recovery("screenshot"));
        assert!(!instruction_retries_after_session_recovery("click"));
    }

    #[test]
    fn retry_classification_uses_types_and_rejects_unknown_action_outcomes() {
        use product_os_utilities::ProductOSError;
        use crate::socket_connection_server::SocketConnectionServer;

        for error in [
            ProductOSError::Io("disconnected".into()),
            ProductOSError::Timeout("send deadline".into()),
            ProductOSError::NotFound("socket missing".into()),
        ] {
            assert!(SocketConnectionServer::is_transient_websocket_error(&error));
        }
        for message in [
            "window_socket disconnected",
            "session recovered; retry operation",
            "operation outcome unknown",
        ] {
            assert!(!SocketConnectionServer::is_transient_websocket_error(
                &ProductOSError::GenericError(message.into())
            ));
        }
        assert!(!instruction_retries_after_session_recovery("action"));
    }

    #[test]
    fn ws_poll_timeout_secs_maps_instruction_types() {
        assert_eq!(
            ws_poll_timeout_secs("screenshot"),
            SCREENSHOT_WS_POLL_TIMEOUT_SECS
        );
        assert_eq!(ws_poll_timeout_secs("page_snapshot"), 45);
        assert_eq!(ws_poll_timeout_secs("click"), 30);
        assert_eq!(ws_poll_timeout_secs("action"), 75);
        assert_eq!(ws_poll_timeout_secs("search"), 120);
    }

    #[test]
    fn test_browser_client_stub_exposes_window_registry() {
        use crate::client::test_client::TestBrowserClient;
        use crate::BrowserClient;
        let client = TestBrowserClient;
        assert_eq!(client.get_client_id(), "test-client");
        assert!(client.has_window(&WindowSelect::Visible).unwrap());
        assert_eq!(client.get_windows().unwrap().len(), 1);
    }
}
