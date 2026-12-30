use product_os_pathway::{AdmissionError, CancellationToken, ConcurrencyLimit};
use std::{
    future::Future,
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll, Wake, Waker},
};

struct Probe {
    wakes: Arc<AtomicUsize>,
    panic: bool,
}
impl Wake for Probe {
    fn wake(self: Arc<Self>) {
        self.wakes.fetch_add(1, Ordering::SeqCst);
        assert!(!self.panic, "injected waker panic");
    }
}
fn waker(panic: bool) -> (Waker, Arc<AtomicUsize>) {
    let wakes = Arc::new(AtomicUsize::new(0));
    (
        Waker::from(Arc::new(Probe {
            wakes: wakes.clone(),
            panic,
        })),
        wakes,
    )
}

#[test]
fn cancellation_attempts_all_wakes_even_when_one_panics() {
    let token = CancellationToken::new();
    let probes = [waker(true), waker(false), waker(false), waker(true)];
    let mut waiters: Vec<_> = probes.iter().map(|_| Box::pin(token.cancelled())).collect();
    for (future, (waker, _)) in waiters.iter_mut().zip(&probes) {
        assert!(future
            .as_mut()
            .poll(&mut Context::from_waker(waker))
            .is_pending());
    }
    assert!(catch_unwind(AssertUnwindSafe(|| token.cancel())).is_err());
    for (_, count) in &probes {
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
    assert!(token.is_cancelled());
    for (future, (waker, _)) in waiters.iter_mut().zip(&probes) {
        assert!(future
            .as_mut()
            .poll(&mut Context::from_waker(waker))
            .is_ready());
    }
    token.cancel();
}

#[test]
fn close_attempts_all_wakes_and_preserves_outstanding_permits() {
    let limit = ConcurrencyLimit::new(1, 4).unwrap();
    let held = limit.try_acquire(1).unwrap();
    let probes = [waker(true), waker(false), waker(false), waker(true)];
    let mut waiters: Vec<_> = probes.iter().map(|_| Box::pin(limit.acquire(1))).collect();
    for (future, (waker, _)) in waiters.iter_mut().zip(&probes) {
        assert!(future
            .as_mut()
            .poll(&mut Context::from_waker(waker))
            .is_pending());
    }
    assert_eq!(limit.queued(), 4);
    assert!(catch_unwind(AssertUnwindSafe(|| limit.close())).is_err());
    for (_, count) in &probes {
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
    assert_eq!(limit.queued(), 0);
    for (future, (waker, _)) in waiters.iter_mut().zip(&probes) {
        assert!(matches!(
            future.as_mut().poll(&mut Context::from_waker(waker)),
            Poll::Ready(Err(AdmissionError::Closed))
        ));
    }
    assert_eq!(limit.available(), 0);
    drop(held);
    assert_eq!(limit.available(), 1);
    limit.close();
}
