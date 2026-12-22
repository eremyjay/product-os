#[cfg(feature = "alloc")]
use alloc::{sync::Arc, vec::Vec};

use crate::{Event, EventContext, SchemaError};

/// Error returned by a consumer-provided event hook.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EmitError;

/// Requested diagnostic detail. Producers can check interest before computing it.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum DetailLevel {
    /// Routine operational outcomes.
    Standard,
    /// Additional investigation detail.
    Diagnostic,
    /// High-volume or expensive diagnostic detail.
    Verbose,
}

/// Consumer callback for producer-owned structured events.
pub trait EventHook: Send + Sync + 'static {
    /// Advisory interest check for producers preparing optional detail.
    /// Returning false permits the producer to omit the entire event.
    fn enabled(&self, _descriptor: &crate::EventDescriptor, _detail: DetailLevel) -> bool {
        true
    }

    /// Handles one validated event. The consumer decides level, message,
    /// redaction, sampling, routing, and whether it must be durably stored.
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError>;
}

/// Explicit, cloneable handle passed through builders and request context.
#[derive(Clone)]
pub struct LogTrace {
    hook: HookHandle,
    context: EventContext,
    #[cfg(target_has_atomic = "ptr")]
    statistics: Option<StatisticsHandle>,
}

#[derive(Clone)]
enum HookHandle {
    #[cfg(feature = "alloc")]
    Shared(Arc<dyn EventHook>),
    Static(&'static dyn EventHook),
}

#[cfg(target_has_atomic = "ptr")]
#[derive(Clone)]
enum StatisticsHandle {
    Static(&'static crate::DispatchCounters),
    #[cfg(feature = "alloc")]
    Shared(Arc<crate::DispatchCounters>),
}

#[cfg(target_has_atomic = "ptr")]
impl StatisticsHandle {
    fn counters(&self) -> &crate::DispatchCounters {
        match self {
            Self::Static(counters) => counters,
            #[cfg(feature = "alloc")]
            Self::Shared(counters) => counters,
        }
    }
}

impl core::fmt::Debug for LogTrace {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.debug_struct("LogTrace").finish_non_exhaustive()
    }
}

impl LogTrace {
    /// Creates a hook handle from a consumer implementation.
    #[cfg(feature = "alloc")]
    pub fn new<H: EventHook>(hook: H) -> Self {
        Self {
            hook: HookHandle::Shared(Arc::new(hook)),
            context: EventContext::default(),
            #[cfg(target_has_atomic = "ptr")]
            statistics: None,
        }
    }

    /// Creates a hook handle from a shared consumer implementation.
    #[cfg(feature = "alloc")]
    pub fn from_arc(hook: Arc<dyn EventHook>) -> Self {
        Self {
            hook: HookHandle::Shared(hook),
            context: EventContext::default(),
            #[cfg(target_has_atomic = "ptr")]
            statistics: None,
        }
    }

    /// Creates a handle to a consumer hook with static lifetime and no heap allocation.
    ///
    /// This constructor is useful for embedded `no_std` applications that
    /// cannot provide a global allocator.
    pub const fn from_static(hook: &'static dyn EventHook) -> Self {
        Self {
            hook: HookHandle::Static(hook),
            context: EventContext {
                request_id: None,
                trace_id: None,
                span_id: None,
                operation_id: None,
            },
            #[cfg(target_has_atomic = "ptr")]
            statistics: None,
        }
    }

    /// Creates an explicit no-op handle for consumers that do not need events.
    pub fn noop() -> Self {
        Self::from_static(&NULL_HOOK)
    }

    /// Check whether a consumer is interested in an event at this detail level.
    /// Check before constructing expensive optional fields. Ordinary emit remains
    /// unconditional for compatibility and still validates its input.
    pub fn enabled(&self, descriptor: &crate::EventDescriptor, detail: DetailLevel) -> bool {
        match &self.hook {
            #[cfg(feature = "alloc")]
            HookHandle::Shared(hook) => hook.enabled(descriptor, detail),
            HookHandle::Static(hook) => hook.enabled(descriptor, detail),
        }
    }

    /// Attach correlation defaults to this handle and its future clones.
    ///
    /// An event's explicitly supplied identifiers take precedence. Missing
    /// identifiers inherit the corresponding handle default.
    pub fn with_context(mut self, context: EventContext) -> Self {
        self.context = context.with_defaults(self.context);
        self
    }

    /// Attach caller-owned static counters without allocation.
    ///
    /// Subsequent clones share these counters. Existing clones keep their
    /// previous configuration; attach observation before distributing handles.
    #[cfg(target_has_atomic = "ptr")]
    pub fn with_static_statistics(mut self, counters: &'static crate::DispatchCounters) -> Self {
        self.statistics = Some(StatisticsHandle::Static(counters));
        self
    }

    /// Attach new shared counters and return the host's inspection handle.
    ///
    /// Attach before cloning/injecting this handle into producers. This counts
    /// failures even when producer code ignores the result of `emit`.
    #[cfg(all(feature = "alloc", target_has_atomic = "ptr"))]
    pub fn with_statistics(mut self) -> (Self, Arc<crate::DispatchCounters>) {
        let counters = Arc::new(crate::DispatchCounters::new());
        self.statistics = Some(StatisticsHandle::Shared(counters.clone()));
        (self, counters)
    }

    /// Validates and dispatches an event to the injected hook.
    pub fn emit(&self, event: &Event<'_>) -> Result<(), DispatchError> {
        let event = event.with_context(event.context.with_defaults(self.context));
        let result = event
            .validate()
            .map_err(DispatchError::InvalidSchema)
            .and_then(|()| {
                let result = match &self.hook {
                    #[cfg(feature = "alloc")]
                    HookHandle::Shared(hook) => hook.emit(&event),
                    HookHandle::Static(hook) => hook.emit(&event),
                };
                result.map_err(|_| DispatchError::HookFailed)
            });
        #[cfg(target_has_atomic = "ptr")]
        if let Some(statistics) = &self.statistics {
            statistics.counters().record(result);
        }
        result
    }
}

impl Default for LogTrace {
    fn default() -> Self {
        Self::noop()
    }
}

/// A no-op hook for libraries and tests without a consumer handler.
#[derive(Clone, Copy, Debug, Default)]
pub struct NullHook;

static NULL_HOOK: NullHook = NullHook;

impl EventHook for NullHook {
    fn enabled(&self, _: &crate::EventDescriptor, _: DetailLevel) -> bool {
        false
    }

    fn emit(&self, _event: &Event<'_>) -> Result<(), EmitError> {
        Ok(())
    }
}

/// Fan-out to all supplied consumer hooks. All hooks are attempted even if one
/// fails; an error is returned if any hook failed.
#[cfg(feature = "alloc")]
pub struct CompositeHook {
    hooks: Vec<LogTrace>,
}

#[cfg(feature = "alloc")]
impl CompositeHook {
    /// Creates a composite from explicitly supplied handles.
    pub fn new(hooks: Vec<LogTrace>) -> Self {
        Self { hooks }
    }
}

#[cfg(feature = "alloc")]
impl EventHook for CompositeHook {
    fn enabled(&self, descriptor: &crate::EventDescriptor, detail: DetailLevel) -> bool {
        self.hooks
            .iter()
            .any(|hook| hook.enabled(descriptor, detail))
    }

    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        let mut failed = false;
        for hook in &self.hooks {
            if hook.emit(event).is_err() {
                failed = true;
            }
        }
        if failed {
            Err(EmitError)
        } else {
            Ok(())
        }
    }
}

/// Failure to validate or dispatch an event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DispatchError {
    /// The event's fields do not match its producer descriptor.
    InvalidSchema(SchemaError),
    /// At least one hook rejected or failed to handle the event.
    HookFailed,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EventCode, EventDescriptor};
    #[cfg(feature = "alloc")]
    use alloc::vec;
    use core::sync::atomic::{AtomicUsize, Ordering};

    static DESCRIPTOR: EventDescriptor = EventDescriptor::new(
        EventCode::new("product_os.test.dispatched"),
        "Test event",
        "During test",
        &[],
    )
    .with_outcome(crate::EventOutcome::Observed);

    #[cfg(feature = "alloc")]
    struct Counter(Arc<AtomicUsize>);
    #[cfg(feature = "alloc")]
    impl EventHook for Counter {
        fn emit(&self, _event: &Event<'_>) -> Result<(), EmitError> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    #[cfg(all(feature = "alloc", target_has_atomic = "ptr"))]
    #[test]
    fn counters_observe_ignored_errors_and_survive_composition() {
        struct Reject(Arc<AtomicUsize>);
        impl EventHook for Reject {
            fn emit(&self, _: &Event<'_>) -> Result<(), EmitError> {
                self.0.fetch_add(1, Ordering::Relaxed);
                Err(EmitError)
            }
        }
        let calls = Arc::new(AtomicUsize::new(0));
        let (failed, failed_stats) = LogTrace::new(Reject(calls.clone())).with_statistics();
        let clone = failed.clone();
        let invalid_fields = [crate::EventField::new(
            "undeclared",
            crate::FieldValue::Code("value"),
        )];
        let _ = failed.emit(&Event::new(&DESCRIPTOR, &invalid_fields));
        assert_eq!(calls.load(Ordering::Relaxed), 0);
        let _ = clone.emit(&Event::new(&DESCRIPTOR, &[]));
        let (accepted, accepted_stats) = LogTrace::noop().with_statistics();
        let (composite, composite_stats) =
            LogTrace::new(CompositeHook::new(vec![failed, accepted])).with_statistics();
        let _ = composite.emit(&Event::new(&DESCRIPTOR, &[]));
        assert_eq!(calls.load(Ordering::Relaxed), 2);
        assert_eq!(
            failed_stats.snapshot(),
            crate::DispatchSnapshot {
                delivered: 0,
                invalid_schema: 1,
                hook_failed: 2
            }
        );
        assert_eq!(accepted_stats.snapshot().delivered, 1);
        assert_eq!(composite_stats.snapshot().hook_failed, 1);
    }

    #[cfg(target_has_atomic = "ptr")]
    #[test]
    fn static_counters_work_without_allocating() {
        static STATS: crate::DispatchCounters = crate::DispatchCounters::new();
        let hook = LogTrace::noop().with_static_statistics(&STATS);
        let _ = hook.emit(&Event::new(&DESCRIPTOR, &[]));
        assert_eq!(STATS.snapshot().delivered, 1);
    }

    #[test]
    fn no_op_hook_accepts_events() {
        assert!(LogTrace::noop().emit(&Event::new(&DESCRIPTOR, &[])).is_ok());
    }

    #[test]
    fn handle_context_fills_missing_ids_without_overriding_event_context() {
        use crate::Identifier;
        struct ContextCheck;
        impl EventHook for ContextCheck {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                static CALLS: AtomicUsize = AtomicUsize::new(0);
                let request = if CALLS.fetch_add(1, Ordering::SeqCst) == 0 {
                    2
                } else {
                    4
                };
                assert_eq!(event.context.request_id, Some(Identifier([request; 16])));
                assert_eq!(event.context.trace_id, Some(Identifier([3; 16])));
                Ok(())
            }
        }
        static HOOK: ContextCheck = ContextCheck;
        let handle = LogTrace::from_static(&HOOK)
            .with_context(EventContext {
                request_id: Some(Identifier([1; 16])),
                trace_id: Some(Identifier([3; 16])),
                span_id: None,
                operation_id: None,
            })
            .with_context(EventContext {
                request_id: Some(Identifier([2; 16])),
                trace_id: None,
                span_id: None,
                operation_id: None,
            });
        let _ = handle.clone().emit(&Event::new(&DESCRIPTOR, &[]));
        let _ = handle.emit(&Event::new(&DESCRIPTOR, &[]).with_context(EventContext {
            request_id: Some(Identifier([4; 16])),
            trace_id: None,
            span_id: None,
            operation_id: None,
        }));
    }

    #[test]
    fn static_hook_dispatches_without_shared_ownership() {
        static CALLS: AtomicUsize = AtomicUsize::new(0);
        struct StaticCounter;
        impl EventHook for StaticCounter {
            fn emit(&self, _event: &Event<'_>) -> Result<(), EmitError> {
                CALLS.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        }
        static HOOK: StaticCounter = StaticCounter;
        assert!(LogTrace::from_static(&HOOK)
            .emit(&Event::new(&DESCRIPTOR, &[]))
            .is_ok());
        assert_eq!(CALLS.load(Ordering::SeqCst), 1);
    }

    #[cfg(feature = "alloc")]
    #[test]
    fn composite_dispatches_to_every_hook() {
        let calls = Arc::new(AtomicUsize::new(0));
        let composite = CompositeHook::new(vec![
            LogTrace::new(Counter(calls.clone())),
            LogTrace::new(Counter(calls.clone())),
        ]);
        assert!(LogTrace::new(composite)
            .emit(&Event::new(&DESCRIPTOR, &[]))
            .is_ok());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }
}
