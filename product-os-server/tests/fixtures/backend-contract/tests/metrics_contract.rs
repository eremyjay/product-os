#![cfg(feature = "prometheus")]

use product_os_http_body::BodyExt;
use product_os_routing::shared::{self, observability::MetricsLayer};
use tower::{Layer, ServiceExt};

#[tokio::test]
async fn shared_metrics_collect_without_recording_request_paths() {
    let mut router = product_os_routing::ProductOSRouter::new();
    router.add_route(
        "/users/:id",
        shared::MethodRouter::new().get(|| async { "ok" }),
    );
    let service = router.into_shared_service();
    let response = MetricsLayer::new()
        .layer(service)
        .oneshot(
            shared::RequestBuilder::new()
                .uri("/users/private-user-token?access_token=query-secret")
                .body(shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), shared::StatusCode::OK);

    let metrics = shared::observability::metrics_handler().await;
    assert_eq!(metrics.status(), shared::StatusCode::OK);
    let exposition = metrics.into_body().collect().await.unwrap().to_bytes();
    let exposition = String::from_utf8(exposition.to_vec()).unwrap();

    assert!(exposition.contains("http_requests_total{method=\"GET\",status=\"200\"}"));
    assert!(exposition.contains("http_request_duration_seconds_count{method=\"GET\"}"));
    assert!(exposition.contains("http_active_requests 0"));
    assert!(!exposition.contains("/users/private-user-token"));
    assert!(!exposition.contains("private-user-token"));
    assert!(!exposition.contains("query-secret"));
}
