use product_os_pathway::{CancellationToken, ConcurrencyLimit};
use std::{
    future::Future,
    sync::{mpsc, Arc},
    task::{Context, RawWaker, RawWakerVTable, Wake, Waker},
    time::Duration,
};

struct ReentrantWake(Box<dyn Fn() + Send + Sync>);
impl Wake for ReentrantWake {
    fn wake(self: Arc<Self>) {}
    fn wake_by_ref(self: &Arc<Self>) {}
}

struct CloneCallback(Box<dyn Fn() + Send + Sync>);

unsafe fn clone_raw(data: *const ()) -> RawWaker {
    // The vtable always receives a pointer created from Arc<CloneCallback>.
    let value = std::mem::ManuallyDrop::new(unsafe { Arc::<CloneCallback>::from_raw(data.cast()) });
    (value.0)();
    RawWaker::new(Arc::into_raw(Arc::clone(&value)).cast(), &CLONE_VTABLE)
}

unsafe fn wake_raw(data: *const ()) {
    drop(unsafe { Arc::<CloneCallback>::from_raw(data.cast()) });
}

unsafe fn wake_by_ref_raw(_: *const ()) {}

unsafe fn drop_raw(data: *const ()) {
    drop(unsafe { Arc::<CloneCallback>::from_raw(data.cast()) });
}

static CLONE_VTABLE: RawWakerVTable =
    RawWakerVTable::new(clone_raw, wake_raw, wake_by_ref_raw, drop_raw);

fn clone_callback_waker(callback: impl Fn() + Send + Sync + 'static) -> Waker {
    let data = Arc::into_raw(Arc::new(CloneCallback(Box::new(callback)))).cast();
    // Every vtable operation preserves the matching Arc ownership contract.
    unsafe { Waker::from_raw(RawWaker::new(data, &CLONE_VTABLE)) }
}
impl Drop for ReentrantWake {
    fn drop(&mut self) {
        (self.0)();
    }
}

fn completes(job: impl FnOnce() + Send + 'static) {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        job();
        send.send(()).unwrap();
    });
    receive
        .recv_timeout(Duration::from_secs(2))
        .expect("waker destructor blocked on a held lock");
}

#[test]
fn admission_releases_waiter_wakers_outside_lock() {
    for mode in 0..3 {
        completes(move || {
            let limit = ConcurrencyLimit::new(1, 1).unwrap();
            let held = limit.try_acquire(1).unwrap();
            let mut waiter = Box::pin(limit.acquire(1));
            let callback_limit = limit.clone();
            let waker = Waker::from(Arc::new(ReentrantWake(Box::new(move || {
                let _ = callback_limit.available();
            }))));
            assert!(waiter
                .as_mut()
                .poll(&mut Context::from_waker(&waker))
                .is_pending());
            drop(waker);
            match mode {
                0 => {
                    assert!(waiter
                        .as_mut()
                        .poll(&mut Context::from_waker(Waker::noop()))
                        .is_pending());
                }
                1 => {
                    drop(waiter);
                    drop(held);
                    return;
                }
                _ => {
                    drop(held);
                    assert!(waiter
                        .as_mut()
                        .poll(&mut Context::from_waker(Waker::noop()))
                        .is_ready());
                    return;
                }
            }
            drop(waiter);
            drop(held);
        });
    }
}

#[test]
fn cancellation_releases_waiter_wakers_outside_lock() {
    for replace in [false, true] {
        completes(move || {
            let token = CancellationToken::new();
            let mut waiter = Box::pin(token.cancelled());
            let callback_token = token.clone();
            let waker = Waker::from(Arc::new(ReentrantWake(Box::new(move || {
                let _ = callback_token.is_cancelled();
            }))));
            assert!(waiter
                .as_mut()
                .poll(&mut Context::from_waker(&waker))
                .is_pending());
            drop(waker);
            if replace {
                assert!(waiter
                    .as_mut()
                    .poll(&mut Context::from_waker(Waker::noop()))
                    .is_pending());
            }
            drop(waiter);
        });
    }
}

#[test]
fn custom_waker_cloning_does_not_hold_admission_or_cancellation_locks() {
    completes(|| {
        let limit = ConcurrencyLimit::new(1, 1).unwrap();
        let held = limit.try_acquire(1).unwrap();
        let mut waiter = Box::pin(limit.acquire(1));
        let callback_limit = limit.clone();
        let waker = clone_callback_waker(move || {
            let _ = callback_limit.available();
        });
        assert!(waiter
            .as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending());
        drop(held);
        assert!(waiter
            .as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_ready());
    });
    completes(|| {
        let token = CancellationToken::new();
        let mut waiter = Box::pin(token.cancelled());
        let callback_token = token.clone();
        let waker = clone_callback_waker(move || {
            let _ = callback_token.is_cancelled();
        });
        assert!(waiter
            .as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_pending());
        token.cancel();
        assert!(waiter
            .as_mut()
            .poll(&mut Context::from_waker(&waker))
            .is_ready());
    });
}
