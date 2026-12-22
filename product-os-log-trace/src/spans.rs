//! Backend-independent, explicitly scoped operation spans.
//!
//! A span is ended once on completion or when its handle is dropped. Events
//! remain independent of spans and their sampling decisions.

use crate::{EventField, FieldDescriptor, FieldKind, Identifier, SchemaError};
use alloc::{boxed::Box, string::String, sync::Arc};
use core::{
    future::Future,
    pin::Pin,
    sync::atomic::{AtomicUsize, Ordering},
    task::{Context, Poll},
};

/// W3C span identifier. Zero is invalid.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SpanId([u8; 8]);

impl SpanId {
    /// Construct a nonzero span identifier.
    pub fn new(bytes: [u8; 8]) -> Option<Self> {
        if bytes == [0; 8] {
            None
        } else {
            Some(Self(bytes))
        }
    }

    /// Return the identifier bytes.
    pub const fn bytes(self) -> [u8; 8] {
        self.0
    }
}

/// Propagatable span context. Incoming context is untrusted correlation data.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SpanContext {
    trace_id: Identifier,
    span_id: SpanId,
    flags: u8,
    trace_state: String,
    remote: bool,
}

impl SpanContext {
    /// Attach this span's distributed identifiers to an event context.
    pub fn apply_to(&self, mut context: crate::EventContext) -> crate::EventContext {
        context.trace_id = Some(self.trace_id);
        context.span_id = crate::SpanIdentifier::new(self.span_id.bytes());
        context
    }

    /// Construct context with nonzero identifiers and bounded, printable trace state.
    /// The transport propagator must also validate the W3C trace-state grammar.
    pub fn new(
        trace_id: Identifier,
        span_id: SpanId,
        flags: u8,
        trace_state: &str,
        remote: bool,
    ) -> Option<Self> {
        if trace_id.0 == [0; 16]
            || trace_state.len() > 512
            || !trace_state.bytes().all(|b| (0x20..=0x7e).contains(&b))
        {
            return None;
        }
        Some(Self {
            trace_id,
            span_id,
            flags,
            trace_state: String::from(trace_state),
            remote,
        })
    }
    /// Trace identifier.
    pub const fn trace_id(&self) -> Identifier {
        self.trace_id
    }
    /// Span identifier.
    pub const fn span_id(&self) -> SpanId {
        self.span_id
    }
    /// W3C trace flags.
    pub const fn flags(&self) -> u8 {
        self.flags
    }
    /// W3C trace state.
    pub fn trace_state(&self) -> &str {
        &self.trace_state
    }
    /// Whether the context originated in another process.
    pub const fn is_remote(&self) -> bool {
        self.remote
    }
}

/// Role of an operation in a distributed trace.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpanKind {
    /// Local work.
    Internal,
    /// Incoming request.
    Server,
    /// Outgoing request.
    Client,
    /// Publishing asynchronous work.
    Producer,
    /// Processing asynchronous work.
    Consumer,
}

/// Final outcome of an operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpanOutcome {
    /// Work completed without an observed error.
    Completed,
    /// Work failed.
    Failed,
    /// Work was cancelled or ended before a result was known.
    Interrupted,
}

/// Stable operation name and approved attribute schema.
#[derive(Clone, Copy, Debug)]
pub struct SpanDescriptor {
    /// Stable, low-cardinality operation name.
    pub name: &'static str,
    /// Operation role.
    pub kind: SpanKind,
    /// Approved attributes.
    pub fields: &'static [FieldDescriptor],
}

impl SpanDescriptor {
    /// Create a descriptor.
    pub const fn new(
        name: &'static str,
        kind: SpanKind,
        fields: &'static [FieldDescriptor],
    ) -> Self {
        Self { name, kind, fields }
    }

    /// Validate attributes with the same rules used for events.
    pub fn validate(&self, fields: &[EventField<'_>]) -> Result<(), SchemaError> {
        for (index, field) in fields.iter().enumerate() {
            let allowed = self
                .fields
                .iter()
                .find(|f| f.key == field.key)
                .ok_or(SchemaError::UnknownField)?;
            if fields[..index].iter().any(|f| f.key == field.key) {
                return Err(SchemaError::DuplicateField);
            }
            if field.value.kind() != allowed.kind {
                return Err(SchemaError::InvalidValueKind);
            }
            if !matches!(
                allowed.kind,
                FieldKind::Code
                    | FieldKind::DiagnosticText
                    | FieldKind::Signed
                    | FieldKind::Measurement(_)
                    | FieldKind::Count
                    | FieldKind::DurationMs
                    | FieldKind::StatusCode
                    | FieldKind::Bool
            ) {
                return Err(SchemaError::InvalidValueKind);
            }
            if let crate::FieldValue::Code(value) = field.value {
                if !allowed.allowed_codes.is_empty() && !allowed.allowed_codes.contains(&value) {
                    return Err(SchemaError::InvalidCodeValue);
                }
            }
        }
        if self
            .fields
            .iter()
            .any(|f| f.required && !fields.iter().any(|v| v.key == f.key))
        {
            return Err(SchemaError::MissingRequiredField);
        }
        Ok(())
    }
}

/// Backend-owned live span. Scope must restore the previous context on return,
/// including unwinding. The callback must be invoked exactly once.
pub trait SpanHandle: Send + Sync + 'static {
    /// Return distributed context if a backend has created one.
    fn context(&self) -> Option<SpanContext>;
    /// Execute a synchronous callback in this span's context.
    fn in_scope(&self, callback: &mut dyn FnMut());
    /// Record an already validated attribute.
    fn record(&self, field: &EventField<'_>);
    /// End the operation. Called once by the owning span.
    fn end(self: Box<Self>, outcome: SpanOutcome);
}

/// Host-provided span implementation. Returning no handle disables this span.
pub trait SpanHook: Send + Sync + 'static {
    /// Start a span with validated fields and an optional explicit parent.
    /// With no explicit parent the backend may use its current context.
    fn start(
        &self,
        descriptor: &'static SpanDescriptor,
        fields: &[EventField<'_>],
        parent: Option<&SpanContext>,
    ) -> Option<Box<dyn SpanHandle>>;
    /// Start an independent root linked to other work. Backends without link support
    /// may decline without affecting the operation.
    fn start_linked(
        &self,
        _descriptor: &'static SpanDescriptor,
        _fields: &[EventField<'_>],
        _links: &[SpanContext],
    ) -> Option<Box<dyn SpanHandle>> {
        None
    }
}

/// Cloneable host-owned span factory. The default is a no-op.
#[derive(Clone, Default)]
pub struct SpanTrace {
    hook: Option<Arc<dyn SpanHook>>,
    counters: Option<Arc<SpanCounters>>,
}

/// Host-readable span start health, independent of event delivery.
#[derive(Default)]
pub struct SpanCounters {
    started: AtomicUsize,
    invalid_schema: AtomicUsize,
    missing_backend: AtomicUsize,
    declined: AtomicUsize,
}

/// A point-in-time view of span start attempts.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SpanSnapshot {
    /// Starts accepted by the backend.
    pub started: usize,
    /// Starts rejected before reaching the backend.
    pub invalid_schema: usize,
    /// Starts attempted without an installed backend.
    pub missing_backend: usize,
    /// Starts declined by an installed backend, including sampling.
    pub declined: usize,
}

impl SpanCounters {
    /// Read the counters without creating another span.
    pub fn snapshot(&self) -> SpanSnapshot {
        SpanSnapshot {
            started: self.started.load(Ordering::Relaxed),
            invalid_schema: self.invalid_schema.load(Ordering::Relaxed),
            missing_backend: self.missing_backend.load(Ordering::Relaxed),
            declined: self.declined.load(Ordering::Relaxed),
        }
    }
}

/// Failure to start an observable span.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpanStartError {
    /// The supplied attributes did not match the descriptor.
    Schema(SchemaError),
    /// The host did not install a backend or the backend declined the span.
    BackendUnavailable,
}

impl SpanTrace {
    /// Install a host-provided hook.
    pub fn new(hook: impl SpanHook) -> Self {
        Self {
            hook: Some(Arc::new(hook)),
            counters: None,
        }
    }
    /// Create a no-op factory.
    pub const fn noop() -> Self {
        Self {
            hook: None,
            counters: None,
        }
    }
    /// Attach counters before cloning the factory.
    pub fn with_statistics(mut self) -> (Self, Arc<SpanCounters>) {
        let counters = Arc::new(SpanCounters::default());
        self.counters = Some(counters.clone());
        (self, counters)
    }

    fn count(&self, counter: impl FnOnce(&SpanCounters) -> &AtomicUsize) {
        if let Some(counters) = &self.counters {
            let _ = counter(counters).fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                Some(value.saturating_add(1))
            });
        }
    }

    fn observe_start(&self, active: bool) {
        if active {
            self.count(|c| &c.started);
        } else if self.hook.is_none() {
            self.count(|c| &c.missing_backend);
        } else {
            self.count(|c| &c.declined);
        }
    }
    /// Start a validated operation. Invalid attributes produce a no-op span.
    pub fn start(
        &self,
        descriptor: &'static SpanDescriptor,
        fields: &[EventField<'_>],
        parent: Option<&SpanContext>,
    ) -> Span {
        self.try_start(descriptor, fields, parent).unwrap_or(Span {
            handle: None,
            descriptor,
        })
    }

    /// Start an independent root with up to eight causal links.
    pub fn start_linked(
        &self,
        descriptor: &'static SpanDescriptor,
        fields: &[EventField<'_>],
        links: &[SpanContext],
    ) -> Result<Span, SchemaError> {
        if let Err(error) = descriptor.validate(fields) {
            self.count(|c| &c.invalid_schema);
            return Err(error);
        }
        let handle = self
            .hook
            .as_ref()
            .and_then(|hook| hook.start_linked(descriptor, fields, &links[..links.len().min(8)]));
        self.observe_start(handle.is_some());
        Ok(Span { handle, descriptor })
    }

    /// Start an operation and report invalid attributes to the caller.
    pub fn try_start(
        &self,
        descriptor: &'static SpanDescriptor,
        fields: &[EventField<'_>],
        parent: Option<&SpanContext>,
    ) -> Result<Span, SchemaError> {
        if let Err(error) = descriptor.validate(fields) {
            self.count(|c| &c.invalid_schema);
            return Err(error);
        }
        let handle = self
            .hook
            .as_ref()
            .and_then(|hook| hook.start(descriptor, fields, parent));
        self.observe_start(handle.is_some());
        Ok(Span { handle, descriptor })
    }

    /// Start a span and distinguish invalid attributes from an unavailable backend.
    pub fn start_active(
        &self,
        descriptor: &'static SpanDescriptor,
        fields: &[EventField<'_>],
        parent: Option<&SpanContext>,
    ) -> Result<Span, SpanStartError> {
        let span = self
            .try_start(descriptor, fields, parent)
            .map_err(SpanStartError::Schema)?;
        if span.is_active() {
            Ok(span)
        } else {
            Err(SpanStartError::BackendUnavailable)
        }
    }
}

/// Owned operation span. Dropping an unfinished span records interruption.
pub struct Span {
    handle: Option<Box<dyn SpanHandle>>,
    descriptor: &'static SpanDescriptor,
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.end(SpanOutcome::Interrupted);
        }
    }
}

impl Span {
    /// Whether the backend accepted this span. This does not guarantee export.
    pub fn is_active(&self) -> bool {
        self.handle.is_some()
    }

    /// Start using a borrowed host hook without allocating a factory.
    pub fn start_with(
        hook: &dyn SpanHook,
        descriptor: &'static SpanDescriptor,
        fields: &[EventField<'_>],
        parent: Option<&SpanContext>,
    ) -> Result<Self, SchemaError> {
        descriptor.validate(fields)?;
        Ok(Self {
            handle: hook.start(descriptor, fields, parent),
            descriptor,
        })
    }
    /// Return the backend's distributed context, if available.
    pub fn context(&self) -> Option<SpanContext> {
        self.handle.as_ref()?.context()
    }
    /// Run synchronous work within this span.
    pub fn in_scope<R>(&self, f: impl FnOnce() -> R) -> R {
        if let Some(handle) = &self.handle {
            let mut f = Some(f);
            let mut result = None;
            handle.in_scope(&mut || {
                result = Some(f.take().expect("span callback invoked once")());
            });
            result.expect("span callback invoked")
        } else {
            f()
        }
    }
    /// Record a declared attribute after validating its kind and code.
    pub fn record<'a>(
        &self,
        field: impl core::borrow::Borrow<EventField<'a>>,
    ) -> Result<(), SchemaError> {
        let field = field.borrow();
        // Validate the individual field without requiring all initial attributes.
        let allowed = self
            .descriptor
            .fields
            .iter()
            .find(|f| f.key == field.key)
            .ok_or(SchemaError::UnknownField)?;
        if field.value.kind() != allowed.kind {
            return Err(SchemaError::InvalidValueKind);
        }
        if !matches!(
            allowed.kind,
            FieldKind::Code
                | FieldKind::DiagnosticText
                | FieldKind::Signed
                | FieldKind::Measurement(_)
                | FieldKind::Count
                | FieldKind::DurationMs
                | FieldKind::StatusCode
                | FieldKind::Bool
        ) {
            return Err(SchemaError::InvalidValueKind);
        }
        if let crate::FieldValue::Code(value) = field.value {
            if !allowed.allowed_codes.is_empty() && !allowed.allowed_codes.contains(&value) {
                return Err(SchemaError::InvalidCodeValue);
            }
        }
        if let Some(handle) = &self.handle {
            handle.record(field);
        }
        Ok(())
    }
    /// End this operation with the specified outcome.
    pub fn end(mut self, outcome: SpanOutcome) {
        if let Some(handle) = self.handle.take() {
            handle.end(outcome);
        }
    }
    /// Scope a future's polls without ending the span when the future completes.
    /// This supports operations that continue into a response body or stream.
    pub fn scope_future<F: Future>(&self, future: F) -> Scoped<'_, F> {
        Scoped {
            span: self,
            future: Box::pin(future),
        }
    }
    /// Scope each poll of a future. Completion ends the span; cancellation
    /// drops it as interrupted. Use explicit outcome handling when needed.
    pub fn instrument<F: Future>(self, future: F) -> Instrumented<F> {
        Instrumented {
            span: Some(self),
            future: Box::pin(future),
            outcome: |_| SpanOutcome::Completed,
        }
    }
    /// Scope a future with an explicit, non-sensitive outcome classifier.
    pub fn instrument_with<F: Future>(
        self,
        future: F,
        outcome: fn(&F::Output) -> SpanOutcome,
    ) -> Instrumented<F> {
        Instrumented {
            span: Some(self),
            future: Box::pin(future),
            outcome,
        }
    }
    /// Scope a fallible future and mark an error result as a failed span.
    pub fn instrument_result<F, T, E>(self, future: F) -> Instrumented<F>
    where
        F: Future<Output = Result<T, E>>,
    {
        Instrumented {
            span: Some(self),
            future: Box::pin(future),
            outcome: |result| {
                if result.is_ok() {
                    SpanOutcome::Completed
                } else {
                    SpanOutcome::Failed
                }
            },
        }
    }
}

/// Future whose span is entered only while it is polled.
pub struct Instrumented<F: Future> {
    span: Option<Span>,
    future: Pin<Box<F>>,
    outcome: fn(&F::Output) -> SpanOutcome,
}

impl<F: Future> Future for Instrumented<F> {
    type Output = F::Output;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let result = match &this.span {
            Some(span) => span.in_scope(|| this.future.as_mut().poll(cx)),
            None => panic!("instrumented future polled after completion"),
        };
        if let Poll::Ready(ref value) = result {
            if let Some(span) = this.span.take() {
                span.end((this.outcome)(value));
            }
        }
        result
    }
}

/// A future polled within a borrowed span. The owner decides when to end it.
pub struct Scoped<'a, F: Future> {
    span: &'a Span,
    future: Pin<Box<F>>,
}

impl<F: Future> Future for Scoped<'_, F> {
    type Output = F::Output;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        this.span.in_scope(|| this.future.as_mut().poll(cx))
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };
    use std::task::{Wake, Waker};

    static DESCRIPTOR: SpanDescriptor =
        SpanDescriptor::new("test.operation", SpanKind::Internal, &[]);

    #[derive(Default)]
    struct State {
        depth: AtomicUsize,
        outcomes: Mutex<Vec<SpanOutcome>>,
    }

    struct Hook(Arc<State>);
    struct Handle(Arc<State>);

    impl SpanHook for Hook {
        fn start(
            &self,
            _: &'static SpanDescriptor,
            _: &[EventField<'_>],
            _: Option<&SpanContext>,
        ) -> Option<Box<dyn SpanHandle>> {
            Some(Box::new(Handle(self.0.clone())))
        }
    }

    impl SpanHandle for Handle {
        fn context(&self) -> Option<SpanContext> {
            None
        }
        fn in_scope(&self, callback: &mut dyn FnMut()) {
            struct Guard<'a>(&'a AtomicUsize);
            impl Drop for Guard<'_> {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, Ordering::SeqCst);
                }
            }
            self.0.depth.fetch_add(1, Ordering::SeqCst);
            let _guard = Guard(&self.0.depth);
            callback();
        }
        fn record(&self, _: &EventField<'_>) {}
        fn end(self: Box<Self>, outcome: SpanOutcome) {
            self.0.outcomes.lock().unwrap().push(outcome);
        }
    }

    struct NoopWake;
    impl Wake for NoopWake {
        fn wake(self: Arc<Self>) {}
    }

    #[test]
    fn completion_failure_and_drop_end_each_span_once() {
        let state = Arc::new(State::default());
        let trace = SpanTrace::new(Hook(state.clone()));
        trace
            .start(&DESCRIPTOR, &[], None)
            .end(SpanOutcome::Completed);
        let mut future = Box::pin(
            trace
                .start(&DESCRIPTOR, &[], None)
                .instrument_result(async { Err::<(), ()>(()) }),
        );
        let waker = Waker::from(Arc::new(NoopWake));
        let mut cx = Context::from_waker(&waker);
        assert_eq!(future.as_mut().poll(&mut cx), Poll::Ready(Err(())));
        drop(future);
        drop(trace.start(&DESCRIPTOR, &[], None));
        assert_eq!(
            *state.outcomes.lock().unwrap(),
            [
                SpanOutcome::Completed,
                SpanOutcome::Failed,
                SpanOutcome::Interrupted
            ]
        );
    }

    #[test]
    fn pending_future_scopes_each_poll_and_borrowed_scope_keeps_span_open() {
        let state = Arc::new(State::default());
        let trace = SpanTrace::new(Hook(state.clone()));
        let span = trace.start(&DESCRIPTOR, &[], None);
        let waker = Waker::from(Arc::new(NoopWake));
        let mut cx = Context::from_waker(&waker);
        let mut future = Box::pin(span.scope_future(core::future::poll_fn(|_| {
            assert_eq!(state.depth.load(Ordering::SeqCst), 1);
            Poll::<()>::Pending
        })));
        assert!(future.as_mut().poll(&mut cx).is_pending());
        assert_eq!(state.depth.load(Ordering::SeqCst), 0);
        drop(future);
        assert!(state.outcomes.lock().unwrap().is_empty());
        span.end(SpanOutcome::Completed);
        assert_eq!(*state.outcomes.lock().unwrap(), [SpanOutcome::Completed]);

        let mut owned = Box::pin(
            trace
                .start(&DESCRIPTOR, &[], None)
                .instrument(core::future::pending::<()>()),
        );
        assert!(owned.as_mut().poll(&mut cx).is_pending());
        drop(owned);
        assert_eq!(
            *state.outcomes.lock().unwrap(),
            [SpanOutcome::Completed, SpanOutcome::Interrupted]
        );
    }
}
