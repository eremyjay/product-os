//! Observes storage wrapper lifetimes without inferring rollback or retry safety.
use crate::{events, ProductOSStoreError};
use product_os_log_trace::{Event, EventField, Explanation, FieldValue, LogTrace};
use std::time::Instant;

pub(crate) struct Operation {
    trace: LogTrace,
    backend: &'static str,
    operation: &'static str,
    started: Instant,
    active: bool,
    measures: crate::StoreMeasures,
}

impl Operation {
    pub(crate) fn new(trace: LogTrace, backend: &'static str, operation: &'static str) -> Self {
        Self {
            trace,
            backend,
            operation,
            started: Instant::now(),
            active: true,
            measures: crate::StoreMeasures::default(),
        }
    }

    #[cfg(feature = "relational_store")]
    pub(crate) fn with_statement_count(mut self, count: usize) -> Self {
        self.measures.statement_count = Some(count as u64);
        self
    }

    #[cfg(feature = "relational_store")]
    pub(crate) fn finish_rows<T>(&mut self, result: &Result<Vec<T>, ProductOSStoreError>) {
        self.measures.result_count = result.as_ref().ok().map(|rows| rows.len() as u64);
        self.finish(result);
    }

    #[cfg(feature = "relational_store")]
    pub(crate) fn finish_optional<T>(&mut self, result: &Result<Option<T>, ProductOSStoreError>) {
        self.measures.result_count = result.as_ref().ok().map(|row| u64::from(row.is_some()));
        self.finish(result);
    }

    #[cfg(feature = "relational_store")]
    pub(crate) fn finish_execute(
        &mut self,
        result: &Result<crate::ExecuteResult, ProductOSStoreError>,
    ) {
        self.measures.rows_affected = result.as_ref().ok().map(|result| result.rows_affected);
        self.finish(result);
    }

    #[cfg(feature = "relational_store")]
    pub(crate) fn finish_transaction(
        &mut self,
        result: &Result<Vec<crate::ExecuteResult>, ProductOSStoreError>,
    ) {
        if let Ok(results) = result {
            self.measures.statements_completed = Some(results.len() as u64);
            self.measures.rows_affected = Some(
                results
                    .iter()
                    .fold(0u64, |sum, result| sum.saturating_add(result.rows_affected)),
            );
        }
        self.finish(result);
    }

    pub(crate) fn finish<T>(&mut self, result: &Result<T, ProductOSStoreError>) {
        // A consumer panic must not be reported as an unfinished backend call.
        self.active = false;
        crate::emit_store_operation_measured(
            &self.trace,
            self.backend,
            self.operation,
            result,
            self.elapsed(),
            self.measures,
        );
    }

    fn elapsed(&self) -> u64 {
        self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
    }
}

impl Drop for Operation {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let panicked = std::thread::panicking();
        let explanation = if self.operation == "decode_rows" {
            "Caller row mapping unwound before returning a result. The backend read had returned, but caller mapping and any caller-side effects are incomplete or unconfirmed. Check the mapping implementation; panic payloads are excluded."
        } else if panicked {
            "The storage call unwound before returning a result. Effects and rollback are unconfirmed; inspect backend state before retrying. Panic payloads are excluded."
        } else {
            "The storage call was dropped before returning a result. Cancellation, caller timeout, or task shutdown may cause this. Effects and rollback are unconfirmed; inspect backend state before retrying."
        };
        let mut fields = vec![
            EventField::new("backend", FieldValue::Code(self.backend)),
            EventField::new("operation", FieldValue::Code(self.operation)),
            EventField::new(
                "stage",
                FieldValue::Code(if self.operation == "decode_rows" {
                    "row_mapping"
                } else {
                    "backend_call"
                }),
            ),
            EventField::new("outcome", FieldValue::Code("unconfirmed")),
            EventField::new(
                "reason",
                FieldValue::Code(if panicked {
                    "panic_unwind"
                } else {
                    "future_dropped"
                }),
            ),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(explanation)
                        .expect("reviewed store interruption explanation"),
                ),
            ),
            EventField::new("duration_ms", FieldValue::DurationMs(self.elapsed())),
        ];
        if let Some(count) = self.measures.statement_count {
            fields.push(EventField::new("statement_count", FieldValue::Count(count)));
        }
        let descriptor = if panicked {
            &events::OPERATION_PANICKED
        } else {
            &events::OPERATION_INTERRUPTED
        };
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    let value = match field.value {
                        FieldValue::Code(value) => value.to_owned(),
                        FieldValue::Explanation(value) => value.as_str().to_owned(),
                        FieldValue::DurationMs(value) | FieldValue::Count(value) => {
                            value.to_string()
                        }
                        _ => panic!("unexpected operation field"),
                    };
                    (field.key.to_owned(), value)
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().to_owned(), fields));
            Ok(())
        }
    }

    #[test]
    fn synchronous_storage_unwind_emits_unconfirmed_outcome() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _observation = Operation::new(trace, "memory", "queue_pop");
            panic!("PRIVATE_backend_payload");
        }));

        assert!(panic.is_err());
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "product_os.store.operation.panicked");
        assert!(rows[0].1.contains(&("backend".into(), "memory".into())));
        assert!(rows[0]
            .1
            .contains(&("operation".into(), "queue_pop".into())));
        assert!(rows[0].1.contains(&("stage".into(), "backend_call".into())));
        assert!(rows[0]
            .1
            .contains(&("reason".into(), "panic_unwind".into())));
        assert!(!format!("{rows:?}").contains("PRIVATE_backend_payload"));
    }
}
