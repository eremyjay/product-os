#![cfg(all(
    feature = "framework_flow",
    not(feature = "framework_axum"),
    feature = "flow_compiled_routes",
))]

use product_os_routing::shared::{Path, StatusCode};
use product_os_routing::ProductOSRouter;
use product_os_routing::{Body, Request};
use tower::ServiceExt;

#[tokio::test]
async fn prepared_routes_remain_correct_after_registration() {
    let mut router = ProductOSRouter::new();
    router.add_get("/items/{id}", |Path(id): Path<u64>| async move {
        id.to_string()
    });
    router.prepare_routes();
    router.add_get("/other", || async { "other" });
    for path in ["/items/42", "/other"] {
        let request = Request::builder().uri(path).body(Body::empty()).unwrap();
        assert_eq!(
            router.clone().oneshot(request).await.unwrap().status(),
            StatusCode::OK
        );
    }
}
