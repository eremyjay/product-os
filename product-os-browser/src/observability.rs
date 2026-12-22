//! Optional host-owned spans for long-running browser operations.

use product_os_log_trace::spans::{SpanContext, SpanDescriptor, SpanKind, SpanTrace};
use std::future::Future;

/// Browser navigation and content retrieval.
pub static DOWNLOAD: SpanDescriptor =
    SpanDescriptor::new("product_os.browser.download", SpanKind::Client, &[]);
/// Browser actor execution.
pub static ACTION: SpanDescriptor =
    SpanDescriptor::new("product_os.browser.action", SpanKind::Internal, &[]);

pub(crate) async fn observe<T, E>(
    trace: &SpanTrace,
    descriptor: &'static SpanDescriptor,
    parent: Option<&SpanContext>,
    operation: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    trace
        .start(descriptor, &[], parent)
        .instrument_result(operation)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{
        spans::{SpanHandle, SpanHook, SpanOutcome},
        EventField,
    };
    use std::{
        sync::{Arc, Mutex},
        task::{Context, Wake, Waker},
    };

    #[derive(Clone, Default)]
    struct Capture(Arc<Mutex<Vec<SpanOutcome>>>);

    impl SpanHook for Capture {
        fn start(
            &self,
            descriptor: &'static SpanDescriptor,
            _: &[EventField<'_>],
            _: Option<&SpanContext>,
        ) -> Option<Box<dyn SpanHandle>> {
            assert!(descriptor.fields.is_empty());
            Some(Box::new(self.clone()))
        }
    }

    impl SpanHandle for Capture {
        fn context(&self) -> Option<SpanContext> {
            None
        }
        fn in_scope(&self, callback: &mut dyn FnMut()) {
            callback();
        }
        fn record(&self, _: &EventField<'_>) {}
        fn end(self: Box<Self>, outcome: SpanOutcome) {
            self.0.lock().unwrap().push(outcome);
        }
    }

    struct NoWake;
    impl Wake for NoWake {
        fn wake(self: Arc<Self>) {}
    }

    #[test]
    fn operation_outcomes_include_cancellation() {
        let capture = Capture::default();
        let trace = SpanTrace::new(capture.clone());
        let waker = Waker::from(Arc::new(NoWake));
        let mut context = Context::from_waker(&waker);
        for result in [Ok::<_, ()>(1), Err(())] {
            let mut operation = Box::pin(observe(&trace, &DOWNLOAD, None, async { result }));
            assert!(operation.as_mut().poll(&mut context).is_ready());
        }
        let mut pending = Box::pin(observe(
            &trace,
            &ACTION,
            None,
            std::future::pending::<Result<(), ()>>(),
        ));
        assert!(pending.as_mut().poll(&mut context).is_pending());
        drop(pending);
        assert_eq!(
            *capture.0.lock().unwrap(),
            [
                SpanOutcome::Completed,
                SpanOutcome::Failed,
                SpanOutcome::Interrupted
            ]
        );
    }
}
