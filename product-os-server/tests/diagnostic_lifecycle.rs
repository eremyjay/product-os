use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
use product_os_server::backend::events;
use std::sync::Mutex;

#[derive(Default)]
struct Capture(Mutex<Vec<(String, String, String)>>);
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
        let get = |key| match event.fields.iter().find(|f| f.key == key).unwrap().value {
            FieldValue::Code(value) => value.to_owned(),
            FieldValue::Explanation(value) => {
                assert!(!value.is_truncated());
                assert!(!value.as_str().contains("PRIVATE"));
                value.as_str().to_owned()
            }
            _ => panic!("unexpected diagnostic value"),
        };
        let explanation = get("explanation");
        assert!(explanation.len() > 40);
        self.0.lock().unwrap().push((
            event.descriptor.code.as_str().to_owned(),
            get("reason"),
            get("outcome"),
        ));
        Ok(())
    }
}

#[test]
fn diagnostic_lifecycle_contracts_preserve_observed_boundaries() {
    static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));
    let capture = &CAPTURE;
    let log = LogTrace::from_static(capture);
    events::emit_server_starting(&log);
    events::emit_log_trace_attached(&log);
    events::emit_http_listener_starting(&log);
    events::emit_listener_started(&log, "http", 0, false);
    events::emit_feature_requested(&log);
    events::emit_feature_not_found(&log);
    let records = capture.0.lock().unwrap();
    assert_eq!(records.len(), 6);
    assert_eq!(
        records
            .iter()
            .map(|r| (r.1.as_str(), r.2.as_str()))
            .collect::<Vec<_>>(),
        vec![
            ("startup_requested", "requested"),
            ("hook_assigned", "assigned"),
            ("listener_setup_requested", "requested"),
            ("listener_bound", "bound"),
            ("dispatch_entered", "entered"),
            ("feature_unregistered", "not_found"),
        ]
    );
}

#[cfg(all(feature = "core", feature = "executor_tokio"))]
#[tokio::test]
async fn diagnostic_lifecycle_actual_hook_assignment() {
    static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));
    let capture = &CAPTURE;
    let mut server: product_os_server::backend::ProductOSServer<
        (),
        product_os_async_executor::TokioExecutor,
        _,
    > = product_os_server::backend::ProductOSServer::new_with_config(
        product_os_server::backend::ServerConfig::new(),
    );
    server.set_log_trace(LogTrace::from_static(capture));
    let records = capture.0.lock().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].0, "product_os.server.log_trace_attached");
    assert_eq!(records[0].2, "assigned");
}
