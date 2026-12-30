#![cfg(all(
    feature = "tower-service",
    feature = "framework-flow",
    not(feature = "framework-axum")
))]

use product_os_http_body::BodyExt;
use product_os_router::{Body, Method, ProductOSRouter, Request, Response, StatusCode};
use std::convert::Infallible;
use tower::ServiceExt;

#[tokio::test]
async fn tower_service_routes_requests_without_pathway_selection() {
    let mut router = ProductOSRouter::new();
    router.add_shared_service(
        "/items/:id",
        Method::GET,
        tower::service_fn(|_: Request<Body>| async {
            Ok::<_, Infallible>(Response::new(Body::from("item")))
        }),
    );

    let response = router
        .into_shared_service()
        .oneshot(
            Request::builder()
                .uri("/items/42")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(body.as_ref(), b"item");
}
