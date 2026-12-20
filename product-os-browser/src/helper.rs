use async_trait::async_trait;

use product_os_request::{HeaderMap, Method, StatusCode};
use product_os_routing::{BeforeResult, RequestData};

/// Timing and correlation captured by the proxy for one HTTP exchange.
#[derive(Clone, Debug, Default)]
pub struct HttpTraceMetadata {
    pub request_id: String,
    pub started_at_ms: u128,
    pub duration_ms: u64,
    pub redirect_url: Option<String>,
}

/// Observes fully-buffered HTTP exchanges flowing through the browser MITM proxy.
/// Implementations must be fast and must not alter browser traffic.
pub trait BrowserNetworkObserver: Send + Sync {
    fn record_http(
        &self,
        browser_id: &str,
        method: &str,
        url: &str,
        request_headers: Vec<(String, String)>,
        request_body: Vec<u8>,
        status: u16,
        response_headers: Vec<(String, String)>,
        response_body: Vec<u8>,
    );
    /// Metadata-aware capture used by current proxy paths. The default preserves existing
    /// observers while letting consumers opt into stable request association and timing.
    fn record_http_with_metadata(
        &self,
        browser_id: &str,
        method: &str,
        url: &str,
        request_headers: Vec<(String, String)>,
        request_body: Vec<u8>,
        status: u16,
        response_headers: Vec<(String, String)>,
        response_body: Vec<u8>,
        _metadata: HttpTraceMetadata,
    ) {
        self.record_http(
            browser_id,
            method,
            url,
            request_headers,
            request_body,
            status,
            response_headers,
            response_body,
        );
    }
    fn record_websocket(
        &self,
        browser_id: &str,
        url: &str,
        direction: &str,
        opcode: &str,
        payload: Vec<u8>,
    );

    /// Metadata emitted by the page automation client (runtime exceptions, CSP violations and
    /// console errors). A default implementation keeps existing observers source-compatible.
    fn record_diagnostic(
        &self,
        _browser_id: &str,
        _kind: &str,
        _message: &str,
        _url: Option<&str>,
        _details: serde_json::Value,
    ) {
    }
}

#[async_trait]
pub trait BrowserHelper: Send + Sync {
    /// When set, identifies a per-client MITM helper (socket automation origin).
    fn helper_origin(&self) -> Option<&str> {
        None
    }

    /// Refreshes proxy navigation attribution when a selected live tab is controlled.
    /// Helpers without a navigation registry may leave this as a no-op.
    fn refresh_navigation_owner(&self, _window_id: &str) {}

    fn set_user_agent(&self, input_agent: &str) -> Option<String>;

    /// Rewrite canonical `___` automation identifiers in runtime eval snippets.
    fn mask_automation_script(&self, script: &str) -> String {
        let _ = script;
        script.to_string()
    }
    async fn alter_text_response(
        &self,
        status: &mut StatusCode,
        headers: &mut HeaderMap,
        contents: &mut String,
        request_data: &RequestData,
    ) -> Result<(), ()>;
    async fn alter_raw_response(
        &self,
        status: &mut StatusCode,
        headers: &mut HeaderMap,
        body: &mut Vec<u8>,
        request_data: &RequestData,
    ) -> Result<(), ()>;
    async fn alter_request(
        &self,
        uri: &mut String,
        method: &mut Method,
        headers: &mut HeaderMap,
        body: &mut Vec<u8>,
    ) -> Result<(), ()>;
    async fn bypass_request(
        &self,
        uri: &mut String,
        method: &mut Method,
        headers: &mut HeaderMap,
        body: &mut Vec<u8>,
    ) -> Result<Option<BeforeResult>, ()>;
}
