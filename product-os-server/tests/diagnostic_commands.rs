use product_os_log_trace::{
    EmitError, Event, EventContext, EventHook, FieldValue, Identifier, LogTrace,
};
use product_os_server::backend::events;
use std::sync::Mutex;

#[derive(Default)]
struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);
impl EventHook for Capture {
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        event.validate().unwrap();
        assert_eq!(event.context.request_id, Some(Identifier([7; 16])));
        for key in [
            "operation",
            "status",
            "reason",
            "explanation",
            "stage",
            "outcome",
        ] {
            let fields: Vec<_> = event
                .fields
                .iter()
                .copied()
                .filter(|f| f.key != key)
                .collect();
            assert!(Event::new(event.descriptor, &fields).validate().is_err());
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
                    FieldValue::StatusCode(v) => v.to_string(),
                    FieldValue::DurationMs(v) => v.to_string(),
                    _ => panic!("unexpected command field"),
                };
                (f.key.to_string(), value)
            })
            .collect();
        self.0
            .lock()
            .unwrap()
            .push((event.descriptor.code.as_str().to_string(), fields));
        Ok(())
    }
}

#[test]
fn diagnostic_command_outcomes_keep_correlation_and_required_detail() {
    static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));
    let log = LogTrace::from_static(&CAPTURE);
    let context = EventContext {
        request_id: Some(Identifier([7; 16])),
        trace_id: None,
        span_id: None,
        operation_id: None,
    };
    for operation in [
        "auth_exchange",
        "status_alive",
        "status_ping",
        "status_announce",
    ] {
        events::emit_command_outcome(&log, context, operation, 200, None, Some(5000));
        events::emit_command_outcome(
            &log,
            context,
            operation,
            504,
            Some("controller_busy"),
            Some(5000),
        );
    }
    for (status, reason) in [
        (400, "invalid_key_exchange_message"),
        (409, "identifier_conflict"),
        (500, "ml_kem_encapsulation_failed"),
        (401, "authentication_denied"),
    ] {
        events::emit_command_outcome(
            &log,
            context,
            "auth_exchange",
            status,
            Some(reason),
            Some(5000),
        );
    }
    events::emit_command_outcome(&log, context, "other", 503, None, None);
    let records = CAPTURE.0.lock().unwrap();
    assert_eq!(records.len(), 13);
    for (code, fields) in records.iter() {
        let get = |key| {
            fields
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
        };
        let status: u16 = get("status").unwrap().parse().unwrap();
        assert!(code.ends_with(if status == 200 {
            "completed"
        } else if status < 500 {
            "rejected"
        } else {
            "failed"
        }));
        assert_eq!(
            get("deadline_ms").is_some(),
            get("reason") == Some("controller_busy")
        );
        if get("reason") == Some("controller_busy") {
            assert_eq!(get("stage"), Some("controller_lock"));
            assert_eq!(get("deadline_ms"), Some("5000"));
        }
        assert_eq!(
            get("outcome"),
            Some(if status == 200 {
                "success_selected"
            } else if status < 500 {
                "rejection_selected"
            } else {
                "failure_selected"
            })
        );
    }
    let successes: std::collections::BTreeSet<_> = records
        .iter()
        .filter(|r| r.0.ends_with("completed"))
        .map(|r| r.1.iter().find(|f| f.0 == "explanation").unwrap().1.clone())
        .collect();
    assert_eq!(successes.len(), 4);
}
