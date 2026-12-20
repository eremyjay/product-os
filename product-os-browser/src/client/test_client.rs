//! Test-only stub [`BrowserClient`] for unit tests.

use async_trait::async_trait;
use product_os_utilities::ProductOSError;
use serde_json::Value;
use std::sync::Arc;

use super::*;
use crate::engine::EngineProcess;
use crate::response::{ResponseContent, SearchResultFormat};
use crate::{Behaviour, Request, SearchKind};

#[derive(Debug)]
pub struct TestBrowserClient;

macro_rules! stub_err {
    () => {
        Err(ProductOSError::GenericError("test stub".into()))
    };
}

#[async_trait]
impl BrowserClient for TestBrowserClient {
    async fn generate_instance(&mut self) -> Result<(), ProductOSError> {
        Ok(())
    }

    fn get_client_id(&self) -> &str {
        "test-client"
    }

    fn get_client_status(&self) -> Result<BrowserClientStatus, ProductOSError> {
        Ok(BrowserClientStatus::Created)
    }

    fn get_window_id(&self, _window: &WindowSelect) -> Result<String, ProductOSError> {
        Ok(String::from("test-window"))
    }

    fn has_window(&self, _window: &WindowSelect) -> Result<bool, ProductOSError> {
        Ok(true)
    }

    fn get_windows(&self) -> Result<Vec<String>, ProductOSError> {
        Ok(vec![String::from("test-window")])
    }

    fn add_helper(&self, _helper: Arc<dyn crate::BrowserHelper>) {}

    fn get_window_status(
        &self,
        _window: &WindowSelect,
    ) -> Result<BrowserWindowStatus, ProductOSError> {
        Ok(BrowserWindowStatus::Idle)
    }

    fn set_window_status(
        &self,
        _window: &WindowSelect,
        _status: BrowserWindowStatus,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    fn get_last_request(&self, _window: &WindowSelect) -> Result<Option<Request>, ProductOSError> {
        Ok(None)
    }

    fn set_last_request(
        &self,
        _window: &WindowSelect,
        _last_request: Request,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn init_client(&mut self) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn start_client(&self) -> Result<EngineProcess, ProductOSError> {
        stub_err!()
    }

    async fn stop_client(&self, _process: EngineProcess) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn init_windows(&self) {}

    async fn gather_windows(&self) -> Result<String, ProductOSError> {
        Ok(String::new())
    }

    async fn wait_for_window_socket(
        &self,
        _window: &WindowSelect,
        _timeout: std::time::Duration,
    ) -> bool {
        true
    }

    async fn sync_tab_registry(&self) -> Result<Vec<String>, ProductOSError> {
        self.get_windows()
    }

    async fn follow_newest_tab_after_click(
        &self,
        _windows_before: &[String],
        _timeout_ms: u64,
    ) -> Result<Option<String>, ProductOSError> {
        Ok(None)
    }

    fn get_active_window_id(&self) -> Result<String, ProductOSError> {
        Ok(String::from("test-window"))
    }

    async fn download_content(
        &self,
        _window: &WindowSelect,
        _request: Request,
        _client_reference: Arc<dyn BrowserClient>,
    ) -> Result<ResponseContent, ProductOSError> {
        stub_err!()
    }

    async fn goto_url(
        &self,
        _window: &WindowSelect,
        _url: &url::Url,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn get_current_content(
        &self,
        _window: &WindowSelect,
        _client_reference: Arc<dyn BrowserClient>,
    ) -> Result<ResponseContent, ProductOSError> {
        stub_err!()
    }

    fn get_cached_content(
        &self,
        _window: &WindowSelect,
    ) -> Result<ResponseContent, ProductOSError> {
        stub_err!()
    }

    async fn update_content(
        &self,
        _window: &WindowSelect,
        _client_reference: Arc<dyn BrowserClient>,
    ) -> Result<ResponseContent, ProductOSError> {
        stub_err!()
    }

    async fn get_constructed_content(
        &self,
        _window: &WindowSelect,
    ) -> Result<String, ProductOSError> {
        Ok(String::new())
    }

    async fn get_window_url(&self, _window: &WindowSelect) -> Result<url::Url, ProductOSError> {
        url::Url::parse("http://localhost/")
            .map_err(|e| ProductOSError::GenericError(format!("{e}")))
    }

    fn get_last_live_window_url(&self, _window: &WindowSelect) -> Option<String> {
        None
    }

    fn get_last_live_window_title(&self, _window: &WindowSelect) -> Option<String> {
        None
    }

    async fn execute_script_for_result(
        &self,
        _window: &WindowSelect,
        _script: String,
        _args: Vec<Value>,
    ) -> Result<Value, ProductOSError> {
        Ok(Value::Null)
    }

    async fn page_snapshot_for_result(
        &self,
        _window: &WindowSelect,
        _options: Value,
    ) -> Result<Value, ProductOSError> {
        Ok(Value::Null)
    }

    async fn execute_script_for_current_content(
        &self,
        _window: &WindowSelect,
        _script: String,
        _args: Vec<Value>,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn alert(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn focus(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn scroll_to(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn focus_on_iframe(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn take_screenshot(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<Vec<u8>, ProductOSError> {
        Ok(vec![])
    }

    async fn take_screenshot_capture(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<crate::screenshot::ScreenshotCapture, ProductOSError> {
        Ok(crate::screenshot::ScreenshotCapture {
            png: vec![],
            width: 0,
            height: 0,
            mode: "viewport".to_string(),
            warnings: Vec::new(),
            capture_diagnostics: None,
            chunks: Vec::new(),
        })
    }

    async fn find(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _result_format: SearchResultFormat,
    ) -> Result<ResultFormat, ProductOSError> {
        stub_err!()
    }

    async fn find_all(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _result_format: SearchResultFormat,
    ) -> Result<Vec<ResultFormat>, ProductOSError> {
        Ok(vec![])
    }

    async fn click(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
        _click_strategy: crate::ClickStrategy,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn double_click(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn right_click(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn click_and_hold(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn release(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn type_text(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _text: String,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn select_by_visible_text(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _text: String,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn select_by_value(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _value: String,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn select_by_position(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _position: i64,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn select_by_xpath(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _xpath_bracket_query: String,
        _behaviour: Behaviour,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn forward(&self, _window: &WindowSelect) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn back(&self, _window: &WindowSelect) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn refresh(&self, _window: &WindowSelect) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn open(&self, _window: &WindowSelect, _url: String) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn close(&self, _window: &WindowSelect) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn switch(&self, _window: &WindowSelect) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn is_visible(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<bool, ProductOSError> {
        Ok(false)
    }

    async fn is_on_screen(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<bool, ProductOSError> {
        Ok(false)
    }

    async fn is_selected(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<bool, ProductOSError> {
        Ok(false)
    }

    async fn is_clickable(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<bool, ProductOSError> {
        Ok(false)
    }

    async fn is_enabled(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _which: i8,
        _behaviour: Behaviour,
    ) -> Result<bool, ProductOSError> {
        Ok(false)
    }

    async fn wait_for_actions(&self, _window: &WindowSelect) {}

    async fn wait_for_actions_for_time(&self, _window: &WindowSelect, _millis: Option<usize>) {}

    async fn wait_for_time(&self, _window: &WindowSelect, _millis: Option<usize>) {}

    async fn wait_until_visible(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _wait: Option<usize>,
        _timeout: Option<usize>,
        _which: Option<i8>,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn wait_until_invisible(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _wait: Option<usize>,
        _timeout: Option<usize>,
        _which: Option<i8>,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn wait_until_more_visible(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _wait: Option<usize>,
        _timeout: Option<usize>,
        _count: Option<i8>,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn wait_until_less_visible(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _wait: Option<usize>,
        _timeout: Option<usize>,
        _count: Option<i8>,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn wait_until_on_screen(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _wait: Option<usize>,
        _timeout: Option<usize>,
        _count: Option<i8>,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn wait_until_match(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _wait: Option<usize>,
        _timeout: Option<usize>,
        _regex: Option<String>,
        _which: i8,
        _look_in: String,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn wait_until_not_match(
        &self,
        _window: &WindowSelect,
        _search: String,
        _search_kind: SearchKind,
        _wait: Option<usize>,
        _timeout: Option<usize>,
        _regex: Option<String>,
        _which: i8,
        _look_in: String,
    ) -> Result<(), ProductOSError> {
        Ok(())
    }

    async fn inject_stealth_scripts(&self, _window: &WindowSelect) -> Result<(), ProductOSError> {
        Ok(())
    }
}
