//! Safe event emission helpers for browser lifecycle and operations.

use product_os_log_trace::LogTrace;
use product_os_request::Method;

use crate::{config::Browser, events};

pub(crate) fn log_browser_created(log_trace: &LogTrace, config: &Browser) {
    events::browser_created(log_trace, &config.kind, config.headless);
}

pub(crate) fn log_proxy_started(log_trace: &LogTrace, _host: &str, port: u16, insecure_port: u16) {
    events::proxy_started(log_trace, port, insecure_port);
}

pub(crate) fn log_client_registered(log_trace: &LogTrace, kind: &str, headless: bool) {
    events::client_registered(log_trace, kind, headless);
}

pub(crate) fn log_ws_server_listening(log_trace: &LogTrace, port: u16, secure: bool) {
    events::socket_started(log_trace, port, secure);
}

pub(crate) fn log_engine_stop(log_trace: &LogTrace, kind: &str) {
    events::engine_stopped(log_trace, kind);
}

pub(crate) fn log_engine_start_failed(log_trace: &LogTrace, kind: &str) {
    events::engine_start_failed(log_trace, kind);
}

pub(crate) fn log_ws_disconnected(log_trace: &LogTrace) {
    events::socket_disconnected(log_trace);
}

pub(crate) fn log_automation_transport(log_trace: &LogTrace, transport: &str, state: &str) {
    events::automation_transport(log_trace, transport, state);
}

pub(crate) fn log_operation_retry(
    log_trace: &LogTrace,
    instruction: &str,
    attempt: u32,
    max_attempts: u32,
    reason: &'static str,
) {
    let operation = match instruction {
        "goto" | "navigate" => "navigate",
        "action" | "click" | "type" => "action",
        "page_snapshot" | "get_content" => "content",
        _ => "other",
    };
    events::operation_retry(log_trace, operation, attempt, max_attempts, reason);
}

pub(crate) fn log_window_initialized(log_trace: &LogTrace) {
    events::window_initialized(log_trace);
}

pub(crate) fn log_session_ready(log_trace: &LogTrace, duration_ms: u64) {
    events::session_ready(log_trace, duration_ms);
}

pub(crate) fn log_session_ready_timeout(log_trace: &LogTrace, duration_ms: u64) {
    events::session_timeout(log_trace, duration_ms);
}

pub(crate) fn log_navigate_start(log_trace: &LogTrace, method: Method) {
    let method = if method == Method::GET {
        "get"
    } else {
        "other"
    };
    events::navigation_started(log_trace, method);
}

pub(crate) fn log_navigate_complete(log_trace: &LogTrace, elapsed_ms: u128) {
    events::navigation_completed(log_trace, elapsed_ms.min(u64::MAX as u128) as u64);
}

pub(crate) fn log_browser_action(log_trace: &LogTrace, action: &str) {
    events::action_submitted(log_trace, action_category(action), 0);
}

pub(crate) fn log_type_action(log_trace: &LogTrace, text_len: usize) {
    events::action_submitted(log_trace, "type", text_len.min(u64::MAX as usize) as u64);
}

pub(crate) fn log_screenshot(log_trace: &LogTrace, mode: &str, bytes: usize) {
    events::screenshot_captured(
        log_trace,
        screenshot_mode(mode),
        bytes.min(u64::MAX as usize) as u64,
    );
}

pub(crate) fn log_script_eval(log_trace: &LogTrace, script_len: usize) {
    events::script_submitted(log_trace, script_len.min(u64::MAX as usize) as u64);
}

fn action_category(action: &str) -> &'static str {
    match action {
        "click" => "click",
        "type" => "type",
        "select" => "select",
        "scroll" => "scroll",
        "navigate" => "navigate",
        "screenshot" => "screenshot",
        "script" | "evaluate" => "script",
        _ => "other",
    }
}

fn screenshot_mode(mode: &str) -> &'static str {
    match mode {
        "viewport" => "viewport",
        "full_page" | "full-page" => "full_page",
        _ => "other",
    }
}
