//! Observe the controller's shutdown-signal wait without losing its error.

extern crate std as real_std;

use product_os_log_trace::LogTrace;
use real_std::io;

use crate::events;

pub(crate) fn observe_shutdown_signal(trace: &LogTrace, result: io::Result<()>) -> io::Result<()> {
    match result {
        Ok(()) => {
            events::emit_operation_completed(trace, "server", "shutdown_signal_received");
            Ok(())
        }
        Err(error) => {
            events::emit_shutdown_signal_failed(trace, &error);
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
    use real_std::{prelude::v1::*, sync::Mutex, vec::Vec};

    struct Capture(Mutex<Vec<(&'static str, &'static str)>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let mut reason = None;
            for field in event.fields {
                if let FieldValue::Explanation(value) = field.value {
                    assert!(!value.as_str().contains("PRIVATE"));
                }
                if let FieldValue::Code(value) = field.value {
                    if field.key == "reason" {
                        reason = Some(value);
                    }
                }
            }
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str(), reason.unwrap()));
            Ok(())
        }
    }

    #[test]
    fn signal_receipt_and_wait_failure_remain_distinct() {
        static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));
        let trace = LogTrace::from_static(&CAPTURE);
        assert!(observe_shutdown_signal(&trace, Ok(())).is_ok());
        let error = observe_shutdown_signal(
            &trace,
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "PRIVATE_SIGNAL",
            )),
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(error.to_string(), "PRIVATE_SIGNAL");
        let records = CAPTURE.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert_ne!(records[0].0, records[1].0);
        assert_eq!(records[0].1, "signal_received");
        assert_eq!(records[1].1, "permission_denied");
    }
}
