#![cfg(feature = "tower-compat")]

use futures::{Future, Stream};
use product_os_flow::{Body, Request, Response, Router};
use product_os_http_body::{BodyExt, Bytes};
use std::{
    pin::Pin,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll},
};
use tower::ServiceExt;

struct TrackedStream {
    polls: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
}

impl Stream for TrackedStream {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.polls.fetch_add(1, Ordering::SeqCst) == 0 {
            Poll::Ready(Some(Ok(Bytes::from_static(b"first chunk"))))
        } else {
            Poll::Pending
        }
    }
}

impl Drop for TrackedStream {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn response_stream_is_polled_on_demand_and_dropped_with_body() {
    futures::executor::block_on(async {
        let polls = Arc::new(AtomicUsize::new(0));
        let drops = Arc::new(AtomicUsize::new(0));
        let mut router = Router::new();
        let handler_polls = polls.clone();
        let handler_drops = drops.clone();
        router.add_get("/stream", move || {
            let polls = handler_polls.clone();
            let drops = handler_drops.clone();
            async move { Response::new(Body::from_stream(TrackedStream { polls, drops })) }
        });
        let request = Request::builder()
            .uri("/stream")
            .body(Body::empty())
            .unwrap();
        let mut response = router.oneshot(request).await.unwrap();
        assert_eq!(
            polls.load(Ordering::SeqCst),
            0,
            "response was buffered eagerly"
        );
        let frame = response.body_mut().frame().await.unwrap().unwrap();
        assert_eq!(frame.into_data().unwrap().as_ref(), b"first chunk");
        assert_eq!(polls.load(Ordering::SeqCst), 1);
        {
            let mut next = Box::pin(response.body_mut().frame());
            let mut cx = Context::from_waker(futures::task::noop_waker_ref());
            assert!(next.as_mut().poll(&mut cx).is_pending());
        }
        assert_eq!(polls.load(Ordering::SeqCst), 2);
        assert_eq!(drops.load(Ordering::SeqCst), 0);
        drop(response);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    });
}
