use product_os_log_trace::tracing::{EventLevel, EventPolicy, TracingEventHook};
use product_os_log_trace_tracing as legacy;

#[test]
fn shim_and_core_share_types_and_policy() {
    let hook: TracingEventHook = legacy::TracingEventHook::new("test", |_| {
        Some(EventPolicy::new(EventLevel::Info, "Completed", &[]))
    });
    let _ = product_os_log_trace::LogTrace::new(hook);
    let policy: Option<EventPolicy> = legacy::product_os_server_default_policy("unmapped");
    assert!(policy.is_none());
}
