#![cfg(feature = "pathway")]

use futures::Stream;
use product_os_flow::{Body, Request, Response, Router};
use product_os_http_body::{BodyExt, Bytes};
use product_os_pathway::{RequestContext, Service};
use std::{
    pin::Pin,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    task::{Context, Poll},
};

struct TrackedStream {
    polls: Arc<AtomicUsize>,
    drops: Arc<AtomicUsize>,
}

impl Stream for TrackedStream {
    type Item = Result<Bytes, std::io::Error>;

    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.polls.fetch_add(1, Ordering::SeqCst) == 0 {
            Poll::Ready(Some(Ok(Bytes::from_static(b"native first chunk"))))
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

#[tokio::test]
async fn native_router_keeps_response_streaming_lazy_and_cancellable() {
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

    let response = router
        .execute(
            Request::builder()
                .uri("/stream")
                .body(Body::empty())
                .unwrap(),
            &RequestContext::new(),
        )
        .await
        .unwrap();
    assert_eq!(polls.load(Ordering::SeqCst), 0);

    let mut body = response.into_body();
    let frame = body.frame().await.unwrap().unwrap();
    assert_eq!(frame.into_data().unwrap().as_ref(), b"native first chunk");
    assert_eq!(polls.load(Ordering::SeqCst), 1);
    drop(body);
    assert_eq!(drops.load(Ordering::SeqCst), 1);
}
