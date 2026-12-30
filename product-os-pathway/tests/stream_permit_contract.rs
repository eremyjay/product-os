use http_body::{Body, Frame};
use product_os_pathway::ConcurrencyLimit;
use std::{
    convert::Infallible,
    future::{poll_fn, Future},
    pin::Pin,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    task::{Context, Poll, Waker},
};

#[derive(Default)]
struct Signal {
    ready: AtomicBool,
    waker: Mutex<Option<Waker>>,
    dropped: AtomicUsize,
}
impl Signal {
    fn finish(&self) {
        self.ready.store(true, Ordering::Release);
        let waker = self.waker.lock().unwrap().take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

struct StreamingBody {
    signal: Arc<Signal>,
    stage: u8,
}
impl Body for StreamingBody {
    type Data = &'static [u8];
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        match self.stage {
            0 => {
                self.stage = 1;
                Poll::Ready(Some(Ok(Frame::data(b"first"))))
            }
            1 => {
                *self.signal.waker.lock().unwrap() = Some(cx.waker().clone());
                if self.signal.ready.load(Ordering::Acquire) {
                    self.stage = 2;
                    Poll::Ready(Some(Ok(Frame::data(b"second"))))
                } else {
                    Poll::Pending
                }
            }
            _ => Poll::Ready(None),
        }
    }
}
impl Drop for StreamingBody {
    fn drop(&mut self) {
        self.signal.dropped.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn permit_covers_stream_completion_and_stream_cancellation() {
    let limit = ConcurrencyLimit::new(1, 0).unwrap();
    for complete in [true, false] {
        let signal = Arc::new(Signal::default());
        let observed = Arc::new(AtomicUsize::new(0));
        let body = StreamingBody {
            signal: signal.clone(),
            stage: 0,
        };
        let observed_body = observed.clone();
        let mut scoped = Box::pin(limit.try_acquire(1).unwrap().scope(async move {
            let mut body = body;
            while let Some(frame) = poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
                let data = frame.unwrap().into_data().unwrap();
                observed_body.fetch_add(data.len(), Ordering::SeqCst);
            }
        }));
        let mut cx = Context::from_waker(Waker::noop());
        assert!(scoped.as_mut().poll(&mut cx).is_pending());
        assert_eq!(observed.load(Ordering::SeqCst), 5);
        assert_eq!(limit.available(), 0);
        if complete {
            signal.finish();
            assert!(scoped.as_mut().poll(&mut cx).is_ready());
            assert_eq!(observed.load(Ordering::SeqCst), 11);
            assert_eq!(limit.available(), 1);
        } else {
            drop(scoped);
            assert_eq!(limit.available(), 1);
        }
        assert_eq!(signal.dropped.load(Ordering::SeqCst), 1);
    }
}
