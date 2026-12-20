#![cfg(feature = "spans")]

use product_os_log_trace::{
    spans::{SpanContext, SpanDescriptor, SpanHandle, SpanHook, SpanKind, SpanOutcome, SpanTrace},
    EventField, FieldDescriptor, FieldValue,
};
use std::{
    cell::Cell,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
    task::{Context, Poll, Wake, Waker},
};

thread_local! { static ACTIVE: Cell<bool> = const { Cell::new(false) }; }
static FIELDS: &[FieldDescriptor] = &[FieldDescriptor::code_with_values(
    "phase",
    &["ready"],
    "Phase",
)];
static OP: SpanDescriptor = SpanDescriptor::new("test.operation", SpanKind::Internal, FIELDS);

#[derive(Clone, Default)]
struct Hook(Arc<Mutex<Vec<SpanOutcome>>>);
struct Handle(Hook);
impl SpanHook for Hook {
    fn start(
        &self,
        _: &'static SpanDescriptor,
        _: &[EventField<'_>],
        _: Option<&SpanContext>,
    ) -> Option<Box<dyn SpanHandle>> {
        Some(Box::new(Handle(self.clone())))
    }
}
impl SpanHandle for Handle {
    fn context(&self) -> Option<SpanContext> {
        None
    }
    fn in_scope(&self, callback: &mut dyn FnMut()) {
        struct Restore(bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                ACTIVE.with(|v| v.set(self.0));
            }
        }
        let _restore = Restore(ACTIVE.with(|v| v.replace(true)));
        callback();
    }
    fn record(&self, _: &EventField<'_>) {}
    fn end(self: Box<Self>, outcome: SpanOutcome) {
        self.0 .0.lock().unwrap().push(outcome);
    }
}
struct NoWake;
impl Wake for NoWake {
    fn wake(self: Arc<Self>) {}
}

#[test]
fn validates_and_ends_once_including_unwind_and_cancel() {
    let hook = Hook::default();
    let trace = SpanTrace::new(hook.clone());
    let good = [EventField::new("phase", FieldValue::Code("ready"))];
    assert!(trace
        .try_start(
            &OP,
            &[EventField::new("phase", FieldValue::Code("secret"))],
            None
        )
        .is_err());
    let span = trace.start(&OP, &good, None);
    assert!(span
        .record(&EventField::new("phase", FieldValue::Code("secret")))
        .is_err());
    span.in_scope(|| assert!(ACTIVE.with(Cell::get)));
    assert!(!ACTIVE.with(Cell::get));
    span.end(SpanOutcome::Completed);
    let span = trace.start(&OP, &good, None);
    assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        span.in_scope(|| panic!("test unwind"));
    }))
    .is_err());
    assert!(!ACTIVE.with(Cell::get));
    drop(span);
    let span = trace.start(&OP, &good, None);
    let mut future = Box::pin(span.instrument(async {
        assert!(ACTIVE.with(Cell::get));
        std::future::pending::<()>().await;
    }));
    let waker = Waker::from(Arc::new(NoWake));
    assert!(matches!(
        Pin::new(&mut future).poll(&mut Context::from_waker(&waker)),
        Poll::Pending
    ));
    assert!(!ACTIVE.with(Cell::get));
    drop(future);
    assert_eq!(
        *hook.0.lock().unwrap(),
        [
            SpanOutcome::Completed,
            SpanOutcome::Interrupted,
            SpanOutcome::Interrupted
        ]
    );
}

#[test]
fn no_op_preserves_results() {
    let span = SpanTrace::noop().start(&OP, &[], None);
    assert_eq!(span.in_scope(|| 42), 42);
    assert!(span.context().is_none());
    span.end(SpanOutcome::Completed);
}
