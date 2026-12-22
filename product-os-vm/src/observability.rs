//! Optional CLI lifecycle observations. Output is kept on stderr.

pub(crate) fn run<T, E>(
    operation: &'static str,
    work: impl FnOnce(&mut &'static str) -> Result<T, E>,
) -> Result<T, E> {
    #[cfg(feature = "observability")]
    {
        return enabled::run(operation, work);
    }
    #[cfg(not(feature = "observability"))]
    {
        let _ = operation;
        work(&mut "prepare")
    }
}

#[cfg(feature = "observability")]
mod enabled {
    use product_os_log_trace::{
        json_lines::JsonLinesHook, tracing::product_os_server_default_policy, Event, EventCode,
        EventDescriptor, EventField, EventOutcome, FieldDescriptor, FieldValue, LogTrace,
    };
    use std::sync::OnceLock;
    use std::time::Instant;

    static FIELDS: &[FieldDescriptor] = &[
        FieldDescriptor::code_with_values(
            "operation",
            &[
                "provision",
                "status",
                "freeze",
                "resume",
                "save",
                "teardown",
                "execute",
                "console",
            ],
            "Mission operation.",
        )
        .required(),
        FieldDescriptor::code_with_values(
            "stage",
            &[
                "prepare",
                "validate",
                "load",
                "provision",
                "freeze",
                "resume",
                "save",
                "teardown",
                "execute",
                "console",
                "persist",
                "console",
            ],
            "Last observed local stage.",
        )
        .required(),
        FieldDescriptor::duration_ms("duration_ms", "Elapsed local operation time.").required(),
    ];
    static STARTED: EventDescriptor = EventDescriptor::new(
        EventCode::new("product_os.vm.operation.started"),
        "Mission operation requested",
        "Before local work begins.",
        FIELDS,
    )
    .with_outcome(EventOutcome::Started);
    static RETURNED: EventDescriptor = EventDescriptor::new(
        EventCode::new("product_os.vm.operation.returned"),
        "Mission operation returned",
        "The local operation returned successfully.",
        FIELDS,
    )
    .with_outcome(EventOutcome::Completed);
    static FAILED: EventDescriptor = EventDescriptor::new(
        EventCode::new("product_os.vm.operation.failed"),
        "Mission operation failed",
        "The local operation returned an error; prior effects may remain.",
        FIELDS,
    )
    .with_outcome(EventOutcome::Failed);
    static INTERRUPTED: EventDescriptor = EventDescriptor::new(
        EventCode::new("product_os.vm.operation.interrupted"),
        "Mission operation interrupted",
        "The local result was not observed.",
        FIELDS,
    )
    .with_outcome(EventOutcome::Interrupted);

    #[cfg(test)]
    #[test]
    fn shared_policy_covers_lifecycle_events() {
        use product_os_log_trace::tracing::validate_policy_coverage;
        for descriptor in [&STARTED, &RETURNED, &FAILED, &INTERRUPTED] {
            let result = validate_policy_coverage(
                descriptor,
                product_os_server_default_policy(descriptor.code.as_str()),
                &[],
            );
            assert!(result.is_ok(), "{}: {result:?}", descriptor.code.as_str());
        }
    }

    fn trace() -> &'static LogTrace {
        static TRACE: OnceLock<LogTrace> = OnceLock::new();
        TRACE.get_or_init(|| {
            if std::env::var_os("PRODUCT_OS_VM_OBSERVABILITY").as_deref()
                == Some(std::ffi::OsStr::new("1"))
            {
                LogTrace::new(JsonLinesHook::new(
                    "product-os-vm",
                    std::io::stderr(),
                    |event| product_os_server_default_policy(event.descriptor.code.as_str()),
                ))
            } else {
                LogTrace::noop()
            }
        })
    }

    struct Observation {
        operation: &'static str,
        context: product_os_log_trace::EventContext,
        stage: &'static str,
        started: Instant,
        finished: bool,
    }
    impl Observation {
        fn emit(&self, descriptor: &'static EventDescriptor) {
            let fields = [
                EventField::new("operation", FieldValue::Code(self.operation)),
                EventField::new("stage", FieldValue::Code(self.stage)),
                EventField::new(
                    "duration_ms",
                    FieldValue::DurationMs(
                        self.started.elapsed().as_millis().min(u64::MAX as u128) as u64,
                    ),
                ),
            ];
            let _ = trace().emit(&Event::new(descriptor, &fields).with_context(self.context));
        }
    }
    impl Drop for Observation {
        fn drop(&mut self) {
            if !self.finished {
                let _ = std::panic::catch_unwind(|| self.emit(&INTERRUPTED));
            }
        }
    }
    pub(super) fn run<T, E>(
        operation: &'static str,
        work: impl FnOnce(&mut &'static str) -> Result<T, E>,
    ) -> Result<T, E> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            use product_os_log_trace::{
                opentelemetry::TracingSpanHook,
                spans::{Span, SpanDescriptor, SpanKind},
            };
            static DESCRIPTOR: SpanDescriptor = SpanDescriptor::new(
                "product_os.vm.mission_operation",
                SpanKind::Internal,
                &[FieldDescriptor::code_with_values(
                    "operation",
                    &[
                        "provision",
                        "status",
                        "freeze",
                        "resume",
                        "save",
                        "teardown",
                        "execute",
                        "console",
                    ],
                    "Mission operation.",
                )
                .required()],
            );
            Span::start_with(
                &TracingSpanHook,
                &DESCRIPTOR,
                &[EventField::new("operation", FieldValue::Code(operation))],
                None,
            )
            .expect("validated mission operation")
        };
        #[cfg(feature = "distributed-tracing")]
        let context = span
            .context()
            .map(|context| context.apply_to(Default::default()))
            .unwrap_or_default();
        #[cfg(not(feature = "distributed-tracing"))]
        let context = Default::default();
        let mut observation = Observation {
            operation,
            context,
            stage: "prepare",
            started: Instant::now(),
            finished: false,
        };
        observation.emit(&STARTED);
        #[cfg(feature = "distributed-tracing")]
        let result = span.in_scope(|| work(&mut observation.stage));
        #[cfg(not(feature = "distributed-tracing"))]
        let result = work(&mut observation.stage);
        observation.finished = true;
        observation.emit(if result.is_ok() { &RETURNED } else { &FAILED });
        #[cfg(feature = "distributed-tracing")]
        span.end(if result.is_ok() {
            product_os_log_trace::spans::SpanOutcome::Completed
        } else {
            product_os_log_trace::spans::SpanOutcome::Failed
        });
        result
    }
}

#[cfg(all(test, feature = "observability"))]
mod tests {
    #[test]
    fn preserves_operation_result() {
        let result = super::run("provision", |stage| {
            *stage = "persist";
            Err::<(), _>(42)
        });
        assert_eq!(result, Err(42));
    }
}
