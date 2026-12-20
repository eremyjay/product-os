#![cfg(feature = "tracing")]
use product_os_log_trace::tracing::event_attributes;
use product_os_log_trace::tracing::*;
use serde_json::Value;

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{
        Event, EventCode, EventDescriptor, EventField, FieldDescriptor, FieldValue,
    };

    static FIELDS: &[FieldDescriptor] = &[
        FieldDescriptor::count("count", "Number of completed records."),
        FieldDescriptor::code("reason", "Static failure category."),
    ];
    static DESCRIPTOR: EventDescriptor = EventDescriptor::new(
        EventCode::new("product_os.test.adapter"),
        "Test adapter event",
        "When testing consumer policy field filtering.",
        FIELDS,
    )
    .with_outcome(::product_os_log_trace::EventOutcome::Observed);

    #[test]
    fn unmapped_events_are_counted_as_hook_failures() {
        let (trace, counters) =
            product_os_log_trace::LogTrace::new(TracingEventHook::new("test", |_| None))
                .with_statistics();
        let fields = [EventField::new("reason", FieldValue::Code("PRIVATE_VALUE"))];
        assert_eq!(
            trace.emit(&Event::new(&DESCRIPTOR, &fields)),
            Err(product_os_log_trace::DispatchError::HookFailed),
        );
        assert_eq!(counters.snapshot().hook_failed, 1);
    }

    #[test]
    fn dispatch_monitor_reports_periodically_and_on_drop() {
        use std::sync::mpsc;
        use std::time::Duration;
        use tracing::{span, subscriber::Interest, Event as TracingEvent, Metadata, Subscriber};

        struct Capture(mpsc::Sender<()>);
        impl Subscriber for Capture {
            fn enabled(&self, _: &Metadata<'_>) -> bool {
                true
            }
            fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
                Interest::always()
            }
            fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
                span::Id::from_u64(1)
            }
            fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
            fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
            fn event(&self, event: &TracingEvent<'_>) {
                if event.metadata().target() == "product_os::log_trace" {
                    let _ = self.0.send(());
                }
            }
            fn enter(&self, _: &span::Id) {}
            fn exit(&self, _: &span::Id) {}
        }
        let (sender, receiver) = mpsc::channel();
        tracing::subscriber::with_default(Capture(sender), || {
            let (trace, counters) =
                product_os_log_trace::LogTrace::new(TracingEventHook::new("test", |_| None))
                    .with_statistics();
            let monitor =
                DispatchMonitor::start("test", counters.clone(), Duration::from_millis(20));
            let invalid = [EventField::new("unknown", FieldValue::Code("test"))];
            assert!(trace.emit(&Event::new(&DESCRIPTOR, &invalid)).is_err());
            receiver.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(trace.emit(&Event::new(&DESCRIPTOR, &invalid)).is_err());
            drop(monitor);
            receiver.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(counters.snapshot().invalid_schema, 2);
        });
    }

    #[test]
    fn host_subscriber_receives_each_configured_verbosity() {
        use product_os_log_trace::LogTrace;
        use std::sync::{Arc, Mutex};
        use tracing::{
            span, subscriber::Interest, Event as TracingEvent, Level, Metadata, Subscriber,
        };

        #[derive(Clone, Default)]
        struct Capture(Arc<Mutex<Vec<(Level, &'static str, Option<String>)>>>);
        impl Subscriber for Capture {
            fn enabled(&self, _: &Metadata<'_>) -> bool {
                true
            }
            fn register_callsite(&self, _: &'static Metadata<'static>) -> Interest {
                Interest::always()
            }
            fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
                span::Id::from_u64(1)
            }
            fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
            fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
            fn event(&self, event: &TracingEvent<'_>) {
                struct Outcome(Option<String>);
                impl tracing::field::Visit for Outcome {
                    fn record_debug(
                        &mut self,
                        _: &tracing::field::Field,
                        _: &dyn core::fmt::Debug,
                    ) {
                    }
                    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
                        if field.name() == "outcome_class" {
                            self.0 = Some(value.to_owned());
                        }
                    }
                }
                let mut outcome = Outcome(None);
                event.record(&mut outcome);
                self.0.lock().unwrap().push((
                    *event.metadata().level(),
                    event.metadata().target(),
                    outcome.0,
                ));
            }
            fn enter(&self, _: &span::Id) {}
            fn exit(&self, _: &span::Id) {}
        }
        let capture = Capture::default();
        tracing::subscriber::with_default(capture.clone(), || {
            for level in [
                EventLevel::Error,
                EventLevel::Warn,
                EventLevel::Info,
                EventLevel::Debug,
                EventLevel::Trace,
            ] {
                let trace = LogTrace::new(TracingEventHook::new("test", move |_| {
                    Some(EventPolicy::new(level, "Test event", &["reason"]))
                }));
                let fields = [EventField::new("reason", FieldValue::Code("test"))];
                trace.emit(&Event::new(&DESCRIPTOR, &fields)).unwrap();
            }
        });
        let expected = [
            Level::ERROR,
            Level::WARN,
            Level::INFO,
            Level::DEBUG,
            Level::TRACE,
        ];
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), expected.len());
        for ((level, target, outcome), expected) in records.iter().zip(expected) {
            assert_eq!(*level, expected);
            assert_eq!(*target, "product_os::log_trace");
            assert_eq!(outcome.as_deref(), Some("observed"));
        }
    }

    #[test]
    fn code_locations_require_schema_and_explicit_export() {
        static LOCATION_EVENT: EventDescriptor = EventDescriptor::new(
            EventCode::new("product_os.test.location"),
            "location test",
            "test only",
            &[FieldDescriptor::code_location("code_location", "source pointer").required()],
        )
        .with_outcome(::product_os_log_trace::EventOutcome::Observed);
        let location = product_os_log_trace::CodeLocation::from_compiler_location(
            "producer",
            "/build/PRIVATE",
            "/build/PRIVATE/src/worker.rs",
            23,
            9,
        )
        .unwrap();
        let fields = [EventField::new(
            "code_location",
            FieldValue::CodeLocation(location),
        )];
        let event = Event::new(&LOCATION_EVENT, &fields);
        assert_eq!(event.validate(), Ok(()));
        assert!(event_attributes(&event, &[]).is_empty());
        let attributes = event_attributes(&event, &["code_location"]);
        assert_eq!(
            attributes["code_location"],
            serde_json::json!({
                "component": "producer", "path": "src/worker.rs", "line": 23, "column": 9,
            })
        );
        assert!(!serde_json::to_string(&attributes)
            .unwrap()
            .contains("PRIVATE"));
        assert!(Event::new(&LOCATION_EVENT, &[]).validate().is_err());
        assert!(Event::new(
            &LOCATION_EVENT,
            &[EventField::new(
                "code_location",
                FieldValue::Code("src/worker.rs")
            )]
        )
        .validate()
        .is_err());
    }

    #[test]
    fn coverage_requires_explicit_justified_omissions() {
        let policy = Some(EventPolicy::new(EventLevel::Warn, "test", &["count"]));
        assert_eq!(
            validate_policy_coverage(&DESCRIPTOR, None, &[]),
            Err(PolicyCoverageError::UnmappedEvent)
        );
        assert_eq!(
            validate_policy_coverage(&DESCRIPTOR, policy, &[]),
            Err(PolicyCoverageError::MissingField("reason"))
        );
        assert!(validate_policy_coverage(
            &DESCRIPTOR,
            policy,
            &[FieldSuppression {
                key: "reason",
                rationale: "Host exports only aggregate counts"
            }]
        )
        .is_ok());
        assert_eq!(
            validate_policy_coverage(
                &DESCRIPTOR,
                policy,
                &[FieldSuppression {
                    key: "reason",
                    rationale: " "
                }]
            ),
            Err(PolicyCoverageError::InvalidSuppression("reason"))
        );
        let typo = Some(EventPolicy::new(EventLevel::Warn, "test", &["counts"]));
        assert_eq!(
            validate_policy_coverage(&DESCRIPTOR, typo, &[]),
            Err(PolicyCoverageError::UnknownField("counts"))
        );
    }

    #[test]
    fn explanation_requires_schema_and_consumer_allowlist() {
        static DETAIL: EventDescriptor = EventDescriptor::new(
            EventCode::new("product_os.test.explained"),
            "Explained failure",
            "After a failed operation",
            &[FieldDescriptor::explanation("explanation", "Reviewed cause summary").required()],
        )
        .with_outcome(::product_os_log_trace::EventOutcome::Failed);
        let text = "database connection refused after 3 attempts".to_owned();
        let fields = [EventField::new(
            "explanation",
            FieldValue::Explanation(
                product_os_log_trace::Explanation::from_reviewed(&text).unwrap(),
            ),
        )];
        let event = Event::new(&DETAIL, &fields);
        assert!(event.validate().is_ok());
        assert!(event_attributes(&event, &[]).is_empty());
        assert_eq!(
            event_attributes(&event, &["explanation"])["explanation"],
            serde_json::json!({"text": text, "truncated": false})
        );
        assert_eq!(
            Event::new(&DETAIL, &[]).validate(),
            Err(product_os_log_trace::SchemaError::MissingRequiredField)
        );
        let wrong = [EventField::new("explanation", FieldValue::Code("refused"))];
        assert_eq!(
            Event::new(&DETAIL, &wrong).validate(),
            Err(product_os_log_trace::SchemaError::InvalidValueKind)
        );
    }

    #[test]
    fn consumer_allowlist_filters_fields_before_forwarding() {
        let fields = [
            EventField::new("count", FieldValue::Count(3)),
            EventField::new("reason", FieldValue::Code("safe_reason")),
        ];
        let event = Event::new(&DESCRIPTOR, &fields);
        let attributes = event_attributes(&event, &["count"]);
        assert_eq!(attributes.len(), 1);
        assert_eq!(attributes.get("count"), Some(&Value::from(3)));
        assert!(!attributes.contains_key("reason"));
    }
}

#[cfg(all(test, feature = "diagnostics"))]
mod diagnostic_policy_tests {
    #[test]
    fn stored_diagnostic_policy_covers_only_safe_summary_fields() {
        for descriptor in product_os_log_trace::diagnostics::ALL {
            assert_eq!(
                super::validate_policy_coverage(
                    descriptor,
                    super::product_os_diagnostics_default_policy(descriptor.code.as_str()),
                    &[]
                ),
                Ok(())
            );
            let policy = super::product_os_server_default_policy(descriptor.code.as_str())
                .expect("shared host fallback");
            assert_eq!(
                super::validate_policy_coverage(descriptor, Some(policy), &[]),
                Ok(())
            );
        }
    }
}
