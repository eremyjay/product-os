use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
use product_os_server::backend::events;
use std::sync::Mutex;

struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);
impl EventHook for Capture {
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        event.validate().unwrap();
        for key in ["reason", "explanation", "stage", "outcome"] {
            let reduced: Vec<_> = event
                .fields
                .iter()
                .copied()
                .filter(|f| f.key != key)
                .collect();
            assert!(Event::new(event.descriptor, &reduced).validate().is_err());
        }
        let fields = event
            .fields
            .iter()
            .map(|f| {
                let value = match f.value {
                    FieldValue::Code(v) => v.to_string(),
                    FieldValue::Explanation(v) => {
                        assert!(!v.is_truncated());
                        assert!(!v.as_str().contains("PRIVATE"));
                        v.as_str().to_string()
                    }
                    _ => panic!("unexpected component field"),
                };
                (f.key.into(), value)
            })
            .collect();
        self.0
            .lock()
            .unwrap()
            .push((event.descriptor.code.as_str().into(), fields));
        Ok(())
    }
}

#[test]
fn diagnostic_component_reviewed_scenarios() {
    static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));
    let log = LogTrace::from_static(&CAPTURE);
    for (component, operation, reason) in [
        ("configuration", "parse_security", "invalid_json"),
        ("configuration", "parse_command_control", "invalid_json"),
        ("configuration", "parse_store", "invalid_json"),
        ("store", "key_value_create", "configuration_error"),
        ("store", "relational_create", "configuration_error"),
        ("store", "key_value_connect", "backend_error"),
        ("store", "relational_connect", "backend_error"),
        ("server", "shutdown_signal_wait", "runtime_error"),
        ("controller", "task_spawn", "task_spawn_error"),
        ("server", "dual_listener_spawn", "task_spawn_error"),
        ("server", "https_listener_spawn", "task_spawn_error"),
        ("server", "http_listener_spawn", "task_spawn_error"),
        ("server", "flow_http_listener_spawn", "task_spawn_error"),
        ("server", "flow_https_listener_spawn", "task_spawn_error"),
        (
            "server",
            "insecure_flow_http_listener_spawn",
            "task_spawn_error",
        ),
        ("server", "dual_listener_start", "listener_error"),
        ("server", "https_listener_start", "listener_error"),
        ("server", "http_listener_start", "listener_error"),
    ] {
        events::emit_operation_failed(&log, component, operation, reason);
    }
    for (component, operation) in [
        ("controller", "feature_added"),
        ("controller", "mutable_feature_added"),
        ("controller", "service_added"),
        ("controller", "mutable_service_added"),
        ("security", "csrf_middleware_enabled"),
        ("server", "controller_initialized"),
        ("server", "shutdown_signal_received"),
        ("store", "key_value_connect"),
        ("store", "relational_connect"),
    ] {
        events::emit_operation_completed(&log, component, operation);
    }
    for (configuration, reason) in [
        ("compression", "deflate_unsupported"),
        ("https_listener", "tls_feature_disabled"),
        ("flow_https_listener", "tls_feature_disabled"),
        ("http_listener", "tokio_executor_disabled"),
    ] {
        events::emit_configuration_warning(&log, configuration, reason);
    }
    events::emit_default_executor_requested(&log);
    let records = CAPTURE.0.lock().unwrap();
    assert_eq!(records.len(), 32);
    for (_, fields) in records.iter() {
        let get = |key| {
            fields
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
        };
        assert!(!get("explanation")
            .unwrap()
            .contains("not classified at this boundary"));
        if get("operation") == Some("shutdown_signal_received") {
            assert_eq!(get("outcome"), Some("signal_received"));
            assert!(get("explanation").unwrap().contains("draining"));
        }
        if get("reason") == Some("tls_feature_disabled") {
            assert_eq!(get("outcome"), Some("listener_skipped"));
        }
    }
}

#[cfg(all(
    feature = "core",
    feature = "executor_tokio",
    any(feature = "framework_axum", feature = "framework_flow"),
    not(feature = "tls")
))]
#[tokio::test]
async fn diagnostic_component_actual_constructor_and_disabled_tls() {
    static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));
    let mut config = product_os_server::backend::ServerConfig::new();
    config.security = Some(serde_json::json!("PRIVATE invalid security configuration"));
    let mut server: product_os_server::backend::ProductOSServer<
        (),
        product_os_async_executor::TokioExecutor,
        _,
    > = product_os_server::backend::ProductOSServer::new_with_executor_with_state_with_config_and_log_trace(
        None,
        config,
        (),
        LogTrace::from_static(&CAPTURE),
    );
    // Invalid startup security fails closed before transport setup.
    assert!(server
        .create_https_server(false, false, Some(0), None, false)
        .await
        .is_err());

    // A valid configuration still rejects HTTPS when TLS is not compiled in.
    let mut disabled_tls_server = product_os_server::backend::ProductOSServer::<
        (),
        product_os_async_executor::TokioExecutor,
        _,
    >::new_with_executor_with_state_with_config_and_log_trace(
        None,
        product_os_server::backend::ServerConfig::new(),
        (),
        LogTrace::from_static(&CAPTURE),
    );
    assert!(disabled_tls_server
        .create_https_server(false, false, Some(0), None, false)
        .await
        .is_err());
    let records = CAPTURE.0.lock().unwrap();
    assert!(records
        .iter()
        .any(|(code, fields)| code.ends_with("operation.failed")
            && fields
                .iter()
                .any(|f| f.0 == "operation" && f.1 == "parse_security")));
    assert!(records
        .iter()
        .any(|(code, _)| code.ends_with("executor.default_requested")));
    assert!(!records
        .iter()
        .any(|(code, fields)| code.ends_with("operation.failed")
            && fields
                .iter()
                .any(|f| f.0 == "operation" && f.1 == "executor_context")));
    assert!(records
        .iter()
        .any(|(code, fields)| code.ends_with("configuration.warning")
            && fields
                .iter()
                .any(|f| f.0 == "outcome" && f.1 == "listener_skipped")));
    assert!(!records
        .iter()
        .any(|(code, _)| code.ends_with("listener.started")));
}

#[cfg(all(
    feature = "core",
    feature = "executor_tokio",
    feature = "framework_axum"
))]
#[test]
fn diagnostic_component_actual_context_unwind_without_runtime() {
    static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _: product_os_server::backend::ProductOSServer<(), product_os_async_executor::TokioExecutor, _> =
            product_os_server::backend::ProductOSServer::new_with_executor_with_state_with_config_and_log_trace(
                None, product_os_server::backend::ServerConfig::new(), (), LogTrace::from_static(&CAPTURE));
    }));
    assert!(
        result.is_err(),
        "existing no-runtime panic must remain observable"
    );
    let records = CAPTURE.0.lock().unwrap();
    assert!(records.iter().any(|(_, fields)| fields
        .iter()
        .any(|f| f.0 == "reason" && f.1 == "context_unwound")));
    assert!(!records.iter().any(|(_, fields)| fields
        .iter()
        .any(|f| f.0 == "reason" && f.1 == "context_acquired")));
}
