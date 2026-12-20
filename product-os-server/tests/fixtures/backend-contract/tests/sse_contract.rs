use futures_util::stream;
use product_os_http_body::BodyExt;
use product_os_routing::shared::{self, Event, MethodRouter, Sse};
use std::convert::Infallible;
use tower::ServiceExt;

#[tokio::test]
async fn shared_sse_handler_is_identical_for_each_backend() {
    let mut router = product_os_routing::ProductOSRouter::new();
    router.add_route(
        "/events",
        MethodRouter::new().get(|| async {
            let events = stream::iter([
                Ok::<_, Infallible>(Event::default().event("ready").data("one")),
                Ok(Event::default().event("done").data("two")),
            ]);
            Sse::new(Box::pin(events))
        }),
    );

    let response = router
        .into_shared_service()
        .oneshot(
            shared::RequestBuilder::new()
                .uri("/events")
                .body(shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), shared::StatusCode::OK);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(
        body,
        "event: ready\ndata: one\n\nevent: done\ndata: two\n\n"
    );
}
