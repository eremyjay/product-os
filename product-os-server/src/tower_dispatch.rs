//! Drive a single owned Tower instance through readiness and call.

use core::future::poll_fn;
use tower::Service;

/// Await readiness and call the same instance, dropping it on cancellation.
pub(crate) async fn dispatch<S, R>(mut service: S, request: R) -> Result<S::Response, S::Error>
where
    S: Service<R>,
{
    poll_fn(|cx| service.poll_ready(cx)).await?;
    service.call(request).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::{
        future::{ready, Future, Ready},
        pin::Pin,
        task::{Context, Poll, Waker},
    };
    use std::boxed::Box;
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    };

    struct Reserved {
        ready: Arc<AtomicBool>,
        reservations: Arc<AtomicUsize>,
        calls: Arc<AtomicUsize>,
        reserved: bool,
    }
    impl Clone for Reserved {
        fn clone(&self) -> Self {
            Self {
                ready: self.ready.clone(),
                reservations: self.reservations.clone(),
                calls: self.calls.clone(),
                reserved: false,
            }
        }
    }
    impl Drop for Reserved {
        fn drop(&mut self) {
            if self.reserved {
                self.reservations.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }
    impl Service<u32> for Reserved {
        type Response = u32;
        type Error = ();
        type Future = Ready<Result<u32, ()>>;
        fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), ()>> {
            if !self.reserved {
                self.reserved = true;
                self.reservations.fetch_add(1, Ordering::SeqCst);
            }
            if self.ready.load(Ordering::SeqCst) {
                Poll::Ready(Ok(()))
            } else {
                Poll::Pending
            }
        }
        fn call(&mut self, request: u32) -> Self::Future {
            assert!(self.reserved, "call must consume the polled instance");
            self.calls.fetch_add(1, Ordering::SeqCst);
            ready(Ok(request + 1))
        }
    }

    #[tokio::test]
    async fn waits_on_the_called_clone_and_releases_cancelled_reservations() {
        let ready = Arc::new(AtomicBool::new(false));
        let reservations = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let service = Reserved {
            ready: ready.clone(),
            reservations: reservations.clone(),
            calls: calls.clone(),
            reserved: false,
        };
        let mut cancelled = Box::pin(dispatch(service.clone(), 1));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(cancelled.as_mut().poll(&mut cx).is_pending());
        assert_eq!(reservations.load(Ordering::SeqCst), 1);
        drop(cancelled);
        assert_eq!(reservations.load(Ordering::SeqCst), 0);
        ready.store(true, Ordering::SeqCst);
        assert_eq!(dispatch(service.clone(), 41).await, Ok(42));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(reservations.load(Ordering::SeqCst), 0);
    }

    struct PendingResponse(Arc<AtomicUsize>);
    impl Future for PendingResponse {
        type Output = Result<(), ()>;
        fn poll(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Self::Output> {
            Poll::Pending
        }
    }
    impl Drop for PendingResponse {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    struct PendingService(Arc<AtomicUsize>);
    impl Service<()> for PendingService {
        type Response = ();
        type Error = ();
        type Future = PendingResponse;
        fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), ()>> {
            Poll::Ready(Ok(()))
        }
        fn call(&mut self, _: ()) -> Self::Future {
            PendingResponse(self.0.clone())
        }
    }
    #[test]
    fn cancellation_drops_in_flight_response() {
        let drops = Arc::new(AtomicUsize::new(0));
        let mut future = Box::pin(dispatch(PendingService(drops.clone()), ()));
        assert!(future
            .as_mut()
            .poll(&mut Context::from_waker(Waker::noop()))
            .is_pending());
        drop(future);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
}
