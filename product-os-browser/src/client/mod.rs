use async_trait::async_trait;
use product_os_utilities::ProductOSError;
use std::fmt::Debug;
use std::sync::Arc;

use crate::actor::Behaviour;
use crate::element::Element;
use crate::request::Request;
use crate::response::{ResponseContent, SearchKind, SearchResultFormat};
use crate::BrowserHelper;

mod scope;
mod socket;

#[cfg(test)]
pub mod test_client;

use crate::engine::EngineProcess;
pub use socket::SocketClient;

#[derive(PartialEq, Clone, Debug, Default)]
pub enum BrowserClientStatus {
    #[default]
    Created,
    Initialized,
    Started,
    Stopped,
}

#[derive(PartialEq, Clone, Debug, Default)]
pub enum BrowserWindowStatus {
    #[default]
    Idle,
    Downloading,
    Parsing,
    Processing,
    Scrolling,
    Clicking,
    Busy,
    Error(String),
}

impl std::fmt::Display for BrowserWindowStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{:?}", self)
    }
}

#[derive(Debug, Default)]
pub struct WindowLastRequest {
    last_request: Option<Request>,
}

impl WindowLastRequest {
    pub fn new(request: Request) -> Self {
        Self {
            last_request: Some(request),
        }
    }
}

#[derive(Debug)]
pub enum WindowSelect {
    Visible,
    Id(String),
    Count(u8),
}

#[derive(Debug, Clone)]
pub enum ResultFormat {
    Element(Element),
    Location(f64, f64),
    Object(serde_json::Value),
    Raw(serde_json::Value),
    Text(String),
    Value(String),
}

#[async_trait]
pub trait BrowserClient: Sync + Send + Debug {
    async fn generate_instance(&mut self) -> Result<(), ProductOSError>;

    fn get_client_id(&self) -> &str;

    /// Per-client MITM automation origin (`socket_identifier`), when applicable.
    fn socket_origin(&self) -> Option<&str> {
        None
    }

    /// Local worker port for the private browser automation socket, when applicable.
    fn socket_port(&self) -> Option<u16> {
        None
    }

    /// Per-client bootstrap hostname alias when script masking is enabled.
    fn bootstrap_host_alias(&self) -> Option<&str> {
        None
    }

    fn get_client_status(&self) -> Result<BrowserClientStatus, ProductOSError>;

    fn get_window_id(&self, window: &WindowSelect) -> Result<String, ProductOSError>;

    /// Returns the generation and readiness of the selected page automation transport.
    /// Backends without a reconnectable page transport may leave this unsupported.
    fn page_transport_state(&self, _window: &WindowSelect) -> Option<PageTransportState> {
        None
    }

    fn has_window(&self, window: &WindowSelect) -> Result<bool, ProductOSError>;

    fn get_windows(&self) -> Result<Vec<String>, ProductOSError>;

    fn add_helper(&self, helper: Arc<dyn BrowserHelper>);

    fn get_window_status(
        &self,
        window: &WindowSelect,
    ) -> Result<BrowserWindowStatus, ProductOSError>;
    fn set_window_status(
        &self,
        window: &WindowSelect,
        status: BrowserWindowStatus,
    ) -> Result<(), ProductOSError>;

    fn get_last_request(&self, window: &WindowSelect) -> Result<Option<Request>, ProductOSError>;
    fn set_last_request(
        &self,
        window: &WindowSelect,
        last_request: Request,
    ) -> Result<(), ProductOSError>;

    async fn init_client(&mut self) -> Result<(), ProductOSError>;
    async fn start_client(&self) -> Result<EngineProcess, ProductOSError>;
    async fn stop_client(&self, process: EngineProcess) -> Result<(), ProductOSError>;

    async fn init_windows(&self);
    async fn gather_windows(&self) -> Result<String, ProductOSError>;
    async fn wait_for_window_socket(
        &self,
        window: &WindowSelect,
        timeout: std::time::Duration,
    ) -> bool;

    /// Merge page-reported and server-registered window ids into the client registry.
    async fn sync_tab_registry(&self) -> Result<Vec<String>, ProductOSError>;
    /// After a click, switch focus to a newly opened tab when detected.
    async fn follow_newest_tab_after_click(
        &self,
        windows_before: &[String],
        timeout_ms: u64,
    ) -> Result<Option<String>, ProductOSError>;

    fn get_active_window_id(&self) -> Result<String, ProductOSError>;

    async fn download_content(
        &self,
        window: &WindowSelect,
        request: Request,
        client_reference: Arc<dyn BrowserClient>,
    ) -> Result<ResponseContent, ProductOSError>;
    /// Navigate via automation `goto` without fetching constructed DOM (for OAuth/login pages).
    async fn goto_url(&self, window: &WindowSelect, url: &url::Url) -> Result<(), ProductOSError>;
    async fn get_current_content(
        &self,
        window: &WindowSelect,
        client_reference: Arc<dyn BrowserClient>,
    ) -> Result<ResponseContent, ProductOSError>;
    fn get_cached_content(&self, window: &WindowSelect) -> Result<ResponseContent, ProductOSError>;
    async fn update_content(
        &self,
        window: &WindowSelect,
        client_reference: Arc<dyn BrowserClient>,
    ) -> Result<ResponseContent, ProductOSError>;

    async fn get_constructed_content(
        &self,
        window: &WindowSelect,
    ) -> Result<String, ProductOSError>;
    async fn get_window_url(&self, window: &WindowSelect) -> Result<url::Url, ProductOSError>;
    fn get_last_live_window_url(&self, window: &WindowSelect) -> Option<String>;
    /// Last title reported by the page automation transport, when available.
    fn get_last_live_window_title(&self, window: &WindowSelect) -> Option<String>;

    /** Actions */
    async fn execute_script_for_result(
        &self,
        window: &WindowSelect,
        script: String,
        args: Vec<serde_json::Value>,
    ) -> Result<serde_json::Value, ProductOSError>;
    async fn page_snapshot_for_result(
        &self,
        window: &WindowSelect,
        options: serde_json::Value,
    ) -> Result<serde_json::Value, ProductOSError>;
    async fn execute_script_for_current_content(
        &self,
        window: &WindowSelect,
        script: String,
        args: Vec<serde_json::Value>,
    ) -> Result<(), ProductOSError>;

    async fn alert(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
    ) -> Result<(), ProductOSError>;
    async fn focus(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError>;
    async fn scroll_to(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError>;
    async fn focus_on_iframe(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError>;
    async fn take_screenshot(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<Vec<u8>, ProductOSError>;
    async fn take_screenshot_capture(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<crate::screenshot::ScreenshotCapture, ProductOSError>;

    async fn find(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        result_format: SearchResultFormat,
    ) -> Result<ResultFormat, ProductOSError>;
    async fn find_all(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError>;

    async fn click(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
        click_strategy: crate::ClickStrategy,
    ) -> Result<(), ProductOSError>;
    async fn double_click(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError>;
    async fn right_click(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError>;
    async fn click_and_hold(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError>;
    async fn release(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError>;

    async fn type_text(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        text: String,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError>;

    /// Type text in one transport action, optionally replacing the target's current value.
    /// Implementations that do not support explicit clearing retain the historical type behavior.
    async fn type_text_with_clear(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        text: String,
        clear: bool,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        let _ = clear;
        self.type_text(window, search, search_kind, which, text, behaviour)
            .await
    }

    async fn select_by_visible_text(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        text: String,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError>;
    async fn select_by_value(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        value: String,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError>;
    async fn select_by_position(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        position: i64,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError>;
    async fn select_by_xpath(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        xpath_bracket_query: String,
        behaviour: Behaviour,
    ) -> Result<(), ProductOSError>;

    async fn forward(&self, window: &WindowSelect) -> Result<(), ProductOSError>;
    async fn back(&self, window: &WindowSelect) -> Result<(), ProductOSError>;

    async fn refresh(&self, window: &WindowSelect) -> Result<(), ProductOSError>;

    async fn open(&self, window: &WindowSelect, url: String) -> Result<(), ProductOSError>;
    async fn close(&self, window: &WindowSelect) -> Result<(), ProductOSError>;
    async fn switch(&self, window: &WindowSelect) -> Result<(), ProductOSError>;

    /** Status features */
    async fn is_visible(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<bool, ProductOSError>;
    async fn is_on_screen(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<bool, ProductOSError>;
    async fn is_selected(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<bool, ProductOSError>;
    async fn is_clickable(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<bool, ProductOSError>;
    async fn is_enabled(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        which: i8,
        behaviour: Behaviour,
    ) -> Result<bool, ProductOSError>;

    /** Waiting features */
    async fn wait_for_actions(&self, window: &WindowSelect);
    async fn wait_for_actions_for_time(&self, window: &WindowSelect, millis: Option<usize>);
    async fn wait_for_time(&self, window: &WindowSelect, millis: Option<usize>);
    async fn wait_until_visible(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        which: Option<i8>,
    ) -> Result<(), ProductOSError>;
    async fn wait_until_invisible(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        which: Option<i8>,
    ) -> Result<(), ProductOSError>;
    async fn wait_until_more_visible(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        count: Option<i8>,
    ) -> Result<(), ProductOSError>;
    async fn wait_until_less_visible(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        count: Option<i8>,
    ) -> Result<(), ProductOSError>;
    async fn wait_until_on_screen(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        count: Option<i8>,
    ) -> Result<(), ProductOSError>;
    async fn wait_until_match(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        regex: Option<String>,
        which: i8,
        look_in: String,
    ) -> Result<(), ProductOSError>;
    async fn wait_until_not_match(
        &self,
        window: &WindowSelect,
        search: String,
        search_kind: SearchKind,
        wait: Option<usize>,
        timeout: Option<usize>,
        regex: Option<String>,
        which: i8,
        look_in: String,
    ) -> Result<(), ProductOSError>;

    /** Bot detection avoidance */
    /// Inject stealth scripts to mask automation signals
    async fn inject_stealth_scripts(&self, window: &WindowSelect) -> Result<(), ProductOSError>;
}

/// Browser-neutral identity for the current page automation connection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PageTransportState {
    pub generation: u64,
    pub ready: bool,
}
