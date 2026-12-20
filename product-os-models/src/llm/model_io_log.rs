//! Compatibility shims for retired raw model transport logging.
//!
//! Request bodies and streaming frames may contain prompts, tool arguments,
//! model output, or provider metadata. These helpers intentionally do not emit
//! or persist transport payloads. The parameter fields remain available so
//! older serialized runner configuration continues to deserialize.

#[allow(dead_code)]
pub(crate) fn transport_stderr_requests_enabled(_verbose_trace_requests: bool) -> bool {
    false
}

#[allow(dead_code)]
pub(crate) fn transport_stderr_stream_enabled(_verbose_trace_stream: bool) -> bool {
    false
}

#[allow(dead_code)]
pub(crate) fn log_ollama_http_request(
    _verbose_trace_requests: bool,
    _kind: &str,
    _endpoint: &str,
    _body: &str,
) {
}

#[allow(dead_code)]
pub(crate) fn log_json_http_request(_verbose_trace_requests: bool, _label: &str, _body: &str) {}

#[allow(dead_code)]
pub(crate) fn log_transport_line(_verbose_trace_stream: bool, _label: &str, _payload: &str) {}
