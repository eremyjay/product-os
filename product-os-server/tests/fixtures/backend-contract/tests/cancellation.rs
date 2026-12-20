use product_os_http_body::{BodyExt, Bytes};
use product_os_routing::backend::{Body, ProductOSRouter, Request, Response};
use std::{
    pin::Pin,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    task::{Context, Poll},
    time::Duration,
};

struct PendingStream(Arc<AtomicBool>);
impl futures_util::Stream for PendingStream {
    type Item = Result<Bytes, std::io::Error>;
    fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Pending
    }
}
impl Drop for PendingStream {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

#[tokio::test]
async fn dropping_a_streaming_response_releases_its_producer() {
    let dropped = Arc::new(AtomicBool::new(false));
    let guard = dropped.clone();
    let mut router = ProductOSRouter::new();
    router.add_backend_get("/pending", move || {
        let guard = guard.clone();
        async move { Response::new(Body::from_stream(PendingStream(guard))) }
    });
    let response = tower::ServiceExt::oneshot(
        router.into_service(),
        Request::builder()
            .uri("/pending")
            .body(product_os_routing::shared::Body::empty())
            .unwrap(),
    )
    .await
    .unwrap();
    let mut body = response.into_body();
    assert!(
        tokio::time::timeout(Duration::from_millis(20), Box::pin(body.frame()))
            .await
            .is_err()
    );
    assert!(!dropped.load(Ordering::SeqCst));
    drop(body);
    assert!(dropped.load(Ordering::SeqCst));
}

#[tokio::test]
async fn portable_early_response_drops_an_unconsumed_upload() {
    use product_os_routing::shared::{self, IntoResponse};

    let dropped = Arc::new(AtomicBool::new(false));
    let guard = dropped.clone();
    let mut router = ProductOSRouter::new();
    router.add_shared_handler("/early", shared::Method::POST, |_: shared::Request| async {
        shared::StatusCode::PAYLOAD_TOO_LARGE.into_response()
    });

    let response = tower::ServiceExt::oneshot(
        router.into_shared_service(),
        shared::RequestBuilder::new()
            .method("POST")
            .uri("/early")
            .body(shared::Body::from_stream(PendingStream(guard)))
            .unwrap(),
    )
    .await
    .unwrap();

    assert_eq!(response.status(), shared::StatusCode::PAYLOAD_TOO_LARGE);
    assert!(dropped.load(Ordering::SeqCst));
}
