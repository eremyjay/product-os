//! Observes state calls whose callers historically discard errors or use defaults.
//! Keys, domains, serialized state and driver text never enter these diagnostics.
use product_os_log_trace::{Event, EventField, Explanation, FieldValue, LogTrace};
use product_os_store::{ProductOSKeyValueStore, ProductOSStoreError, StoreFailureKind};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::time::Instant;

pub(crate) struct ObservedState<'a> {
    store: &'a ProductOSKeyValueStore,
    trace: &'a LogTrace,
}

impl<'a> ObservedState<'a> {
    pub(crate) fn new(store: &'a ProductOSKeyValueStore, trace: &'a LogTrace) -> Self {
        Self { store, trace }
    }

    pub(crate) fn group_specific_get(
        &self,
        key: &str,
        group: &'static str,
    ) -> Result<String, ProductOSStoreError> {
        let started = Instant::now();
        let result = self.store.group_specific_get(key, group);
        observe(
            self.trace,
            "state_read",
            group,
            started,
            result.as_ref().map(|_| ()),
        );
        result
    }

    pub(crate) fn group_specific_set(
        &self,
        key: &str,
        value: &str,
        group: &'static str,
    ) -> Result<(), ProductOSStoreError> {
        let started = Instant::now();
        let result = self.store.group_specific_set(key, value, group);
        observe(
            self.trace,
            "state_write",
            group,
            started,
            result.as_ref().map(|_| ()),
        );
        result
    }

    /// Read optional state while preserving failures distinct from absence.
    pub(crate) fn optional(
        &self,
        key: &str,
        group: &'static str,
    ) -> Result<Option<String>, ProductOSStoreError> {
        match self.group_specific_get(key, group) {
            Ok(value) => Ok(Some(value)),
            Err(ProductOSStoreError::BackendError {
                kind: StoreFailureKind::ValueMissing | StoreFailureKind::TableMissing,
                ..
            }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn set_json<T: Serialize>(&self, key: &str, value: &T, group: &'static str) -> bool {
        match serde_json::to_string(value) {
            Ok(encoded) => self.group_specific_set(key, &encoded, group).is_ok(),
            Err(_) => {
                crate::logging::emit_operation_failed(self.trace, "state_serialization");
                false
            }
        }
    }

    /// Load state for a read-modify-write operation. Only an absent key gets a
    /// default. A failed read or corrupt value must not be overwritten.
    pub(crate) fn json_or_default<T: DeserializeOwned + Default>(
        &self,
        key: &str,
        group: &'static str,
    ) -> Option<T> {
        let started = Instant::now();
        match self.group_specific_get(key, group) {
            Ok(value) => match serde_json::from_str(&value) {
                Ok(decoded) => Some(decoded),
                Err(error) => {
                    let reason = match error.classify() {
                        serde_json::error::Category::Io => "json_io",
                        serde_json::error::Category::Syntax => "json_syntax",
                        serde_json::error::Category::Data => "json_data",
                        serde_json::error::Category::Eof => "json_incomplete",
                    };
                    let fields = [
                        EventField::new("operation", FieldValue::Code("state_decode")),
                        EventField::new("stage", FieldValue::Code(group)),
                        EventField::new("reason", FieldValue::Code(reason)),
                        EventField::new("outcome", FieldValue::Code("skipped")),
                        EventField::new(
                            "explanation",
                            FieldValue::Explanation(Explanation::from_reviewed(
                                "Stored crawler state could not be decoded. The operation was skipped to preserve the existing value; inspect state integrity before retrying.",
                            ).expect("reviewed state explanation")),
                        ),
                        EventField::new(
                            "duration_ms",
                            FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
                        ),
                    ];
                    let _ = self
                        .trace
                        .emit(&Event::new(&crate::events::STATE_DEGRADED, &fields));
                    None
                }
            },
            Err(ProductOSStoreError::BackendError {
                kind: StoreFailureKind::ValueMissing | StoreFailureKind::TableMissing,
                ..
            }) => Some(T::default()),
            Err(_) => None,
        }
    }

    /// Read a throttle counter, defaulting only when it is absent.
    pub(crate) fn counter(&self, key: &str, group: &'static str) -> Option<u32> {
        let started = Instant::now();
        match self.group_specific_get(key, group) {
            Ok(value) => match value.parse::<u32>() {
                Ok(counter) => Some(counter),
                Err(error) => {
                    use std::num::IntErrorKind;
                    let reason = match error.kind() {
                        IntErrorKind::Empty => "integer_empty",
                        IntErrorKind::PosOverflow | IntErrorKind::NegOverflow => "integer_overflow",
                        _ => "integer_invalid",
                    };
                    let fields = [
                        EventField::new("operation", FieldValue::Code("state_decode")),
                        EventField::new("stage", FieldValue::Code(group)),
                        EventField::new("reason", FieldValue::Code(reason)),
                        EventField::new("outcome", FieldValue::Code("skipped")),
                        EventField::new(
                            "explanation",
                            FieldValue::Explanation(Explanation::from_reviewed(
                                "A stored throttle counter is invalid. The current operation was stopped. Earlier writes or queue removals may remain; inspect state integrity before retrying.",
                            ).expect("reviewed counter explanation")),
                        ),
                        EventField::new(
                            "duration_ms",
                            FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
                        ),
                    ];
                    let _ = self
                        .trace
                        .emit(&Event::new(&crate::events::STATE_DEGRADED, &fields));
                    None
                }
            },
            Err(ProductOSStoreError::BackendError {
                kind: StoreFailureKind::ValueMissing | StoreFailureKind::TableMissing,
                ..
            }) => Some(0),
            Err(_) => None,
        }
    }
}

fn observe(
    trace: &LogTrace,
    operation: &'static str,
    stage: &'static str,
    started: Instant,
    result: Result<(), &ProductOSStoreError>,
) {
    let absent = operation == "state_read"
        && matches!(
            result,
            Err(ProductOSStoreError::BackendError {
                kind: StoreFailureKind::ValueMissing | StoreFailureKind::TableMissing,
                ..
            })
        );
    let (reason, outcome, explanation) = if absent {
        (
            "state_absent",
            "absent",
            "The state key or group is absent. The caller will use its existing first-use/default path; absence does not establish whether state was never written or was removed.",
        )
    } else if result.is_err() {
        if operation == "state_read" {
            (
                "state_read_failed",
                "failed",
                "The state read failed and returned no value. Callers using defaults may make revisit or throttle decisions with incomplete state. Check the typed storage cause before treating the key as absent.",
            )
        } else {
            (
                "state_write_failed",
                "failed",
                "The state write failed. Related writes may already have succeeded; active-domain, visit or throttle state may be inconsistent. This event does not establish rollback or safe retry.",
            )
        }
    } else if operation == "state_read" {
        (
            "state_read_returned",
            "returned",
            "The store returned a state value. This does not confirm it decodes correctly, is current, or is consistent with other state reads.",
        )
    } else {
        (
            "state_write_returned",
            "returned",
            "The store accepted one state write. This is not a transaction across related writes, a new-row count, durable persistence, or crawl completion; sink and in-memory backends may also return success.",
        )
    };
    let mut fields = vec![
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed state explanation"),
            ),
        ),
        EventField::new(
            "duration_ms",
            FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
        ),
    ];
    if let Err(error) = result {
        let (reason, explanation) = error.diagnostic_detail();
        fields.push(EventField::new("cause_reason", FieldValue::Code(reason)));
        fields.push(EventField::new(
            "cause_explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed storage cause"),
            ),
        ));
        if let Some(location) = error.diagnostic_location() {
            fields.push(EventField::new(
                "cause_location",
                FieldValue::CodeLocation(location),
            ));
        }
    }
    let descriptor = if result.is_err() && !absent {
        &crate::events::STATE_DEGRADED
    } else {
        &crate::events::STATE_RETURNED
    };
    let _ = trace.emit(&Event::new(descriptor, &fields));
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, EventHook};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    pub(crate) struct Capture(pub(crate) Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    (
                        field.key.to_owned(),
                        match field.value {
                            FieldValue::Code(value) => value.to_owned(),
                            FieldValue::Explanation(value) => value.as_str().to_owned(),
                            FieldValue::DurationMs(value) | FieldValue::Count(value) => {
                                value.to_string()
                            }
                            FieldValue::CodeLocation(value) => {
                                format!("{}:{}", value.component(), value.path())
                            }
                            FieldValue::Identifier(value) => format!("{value:?}"),
                            _ => panic!("unexpected field"),
                        },
                    )
                })
                .collect::<Vec<_>>();
            assert!(!format!("{fields:?}").contains("PRIVATE_"));
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().to_owned(), fields));
            Ok(())
        }
    }

    pub(crate) fn memory_store() -> ProductOSKeyValueStore {
        let mut config = product_os_store::KeyValueStore::default();
        config.kind = product_os_store::KeyValueKind::Memory;
        ProductOSKeyValueStore::try_new(&config).unwrap()
    }

    #[test]
    fn shared_host_hook_delivers_and_filters_all_five_levels() {
        use tracing::{
            span, subscriber::Interest, Event as TracingEvent, Level, Metadata, Subscriber,
        };

        struct Capture {
            records: Arc<Mutex<Vec<(Level, String)>>>,
            maximum: Level,
        }
        impl Subscriber for Capture {
            fn enabled(&self, metadata: &Metadata<'_>) -> bool {
                *metadata.level() <= self.maximum
            }
            fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
                Interest::sometimes()
            }
            fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
                span::Id::from_u64(1)
            }
            fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
            fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
            fn event(&self, event: &TracingEvent<'_>) {
                struct Code(Option<String>);
                impl tracing::field::Visit for Code {
                    fn record_debug(&mut self, _: &tracing::field::Field, _: &dyn std::fmt::Debug) {
                    }
                    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                        if field.name() == "event_code" {
                            self.0 = Some(value.into());
                        }
                    }
                }
                let mut code = Code(None);
                event.record(&mut code);
                if let Some(code) = code.0 {
                    self.records
                        .lock()
                        .unwrap()
                        .push((*event.metadata().level(), code));
                }
            }
            fn enter(&self, _: &span::Id) {}
            fn exit(&self, _: &span::Id) {}
        }
        let mut store = memory_store();
        store.connect().unwrap();
        let trace = product_os_log_trace::tracing::product_os_server_default_hook("crawler-test");
        let records = Arc::new(Mutex::new(Vec::new()));
        let emit = || {
            crate::logging::emit_operation_failed(&trace, "link_search");
            crate::logging::emit_url_rejected(&trace, "invalid_url");
            crate::logging::emit_download_completed(&trace, std::time::Duration::ZERO);
            crate::logging::emit_links_discovered(&trace, 1);
            let _ =
                ObservedState::new(&store, &trace).group_specific_get("PRIVATE_key", "state_group");
        };
        tracing::subscriber::with_default(
            Capture {
                records: records.clone(),
                maximum: Level::TRACE,
            },
            emit,
        );
        assert_eq!(
            *records.lock().unwrap(),
            vec![
                (Level::ERROR, "product_os.crawler.operation.failed".into()),
                (Level::WARN, "product_os.crawler.url.rejected".into()),
                (Level::INFO, "product_os.crawler.download.completed".into()),
                (Level::DEBUG, "product_os.crawler.links.discovered".into()),
                (Level::TRACE, "product_os.crawler.state.returned".into()),
            ]
        );
        records.lock().unwrap().clear();
        tracing::subscriber::with_default(
            Capture {
                records: records.clone(),
                maximum: Level::INFO,
            },
            emit,
        );
        assert_eq!(records.lock().unwrap().len(), 3);
    }

    #[test]
    fn diagnostic_state_real_store_results_and_policy() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        let mut store = memory_store();
        let state = ObservedState::new(&store, &trace);
        assert!(state
            .group_specific_get("PRIVATE_key", "current_rates")
            .is_err());
        assert!(state
            .group_specific_set("PRIVATE_key", "PRIVATE_value", "current_rates")
            .is_err());
        store.connect().unwrap();
        let state = ObservedState::new(&store, &trace);
        assert!(state
            .group_specific_get("PRIVATE_key", "current_rates")
            .is_err());
        state
            .group_specific_set("PRIVATE_key", "PRIVATE_value", "current_rates")
            .unwrap();
        assert_eq!(
            state
                .group_specific_get("PRIVATE_key", "current_rates")
                .unwrap(),
            "PRIVATE_value"
        );
        assert!(state
            .group_specific_get("PRIVATE_other", "current_rates")
            .is_err());
        let records = capture.0.lock().unwrap();
        let reasons: Vec<_> = records
            .iter()
            .map(|(_, fields)| {
                fields
                    .iter()
                    .find(|(key, _)| key == "reason")
                    .unwrap()
                    .1
                    .as_str()
            })
            .collect();
        assert_eq!(
            reasons,
            [
                "state_read_failed",
                "state_write_failed",
                "state_absent",
                "state_write_returned",
                "state_read_returned",
                "state_absent"
            ]
        );
        for (index, (code, fields)) in records.iter().enumerate() {
            assert!(fields.iter().any(|(key, _)| key == "duration_ms"));
            assert!(fields.contains(&("stage".into(), "current_rates".into())));
            assert_eq!(code.ends_with(".degraded"), index < 2);
            assert_eq!(
                fields.iter().any(|(key, _)| key == "cause_reason"),
                !matches!(index, 3 | 4)
            );
        }
        for descriptor in crate::events::ALL {
            product_os_log_trace::tracing::validate_policy_coverage(
                descriptor,
                product_os_log_trace::tracing::product_os_server_default_policy(
                    descriptor.code.as_str(),
                ),
                &[],
            )
            .unwrap();
        }
        use product_os_log_trace::tracing::{product_os_crawler_default_policy, EventLevel};
        assert_eq!(
            product_os_crawler_default_policy(crate::events::STATE_RETURNED.code.as_str())
                .unwrap()
                .level,
            EventLevel::Trace
        );
        assert_eq!(
            product_os_crawler_default_policy(crate::events::STATE_DEGRADED.code.as_str())
                .unwrap()
                .level,
            EventLevel::Warn
        );
    }

    #[test]
    fn diagnostic_state_other_failures_are_not_absence() {
        let capture = Arc::new(Capture::default());
        let trace = LogTrace::from_arc(capture.clone());
        for kind in [
            StoreFailureKind::PathMissing,
            StoreFailureKind::NotConnected,
            StoreFailureKind::PermissionDenied,
            StoreFailureKind::Corrupted,
            StoreFailureKind::Timeout,
            StoreFailureKind::ConnectionDropped,
        ] {
            let error = ProductOSStoreError::BackendError {
                kind,
                stage: "PRIVATE_stage",
                message: "PRIVATE_error".into(),
                location: Some(
                    product_os_log_trace::CodeLocation::new(
                        "product-os-store",
                        "src/state.rs",
                        1,
                        1,
                    )
                    .unwrap(),
                ),
            };
            observe(
                &trace,
                "state_read",
                "active_crawl_domains",
                Instant::now(),
                Err(&error),
            );
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 6);
        assert!(records
            .iter()
            .all(|(code, fields)| code.ends_with(".degraded")
                && fields.contains(&("outcome".into(), "failed".into()))
                && fields.contains(&(
                    "cause_location".into(),
                    "product-os-store:src/state.rs".into()
                ))));
    }
}
