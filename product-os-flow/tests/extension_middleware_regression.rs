#![cfg(feature = "tower-compat")]

use product_os_flow::{Body, Extension, Request, Router, StatusCode};
use tower::ServiceExt;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn extensions_reach_handlers_and_are_isolated_across_router_clones() {
    let mut first = Router::new();
    first.add_get(
        "/items/{id}",
        |Extension(value): Extension<u32>| async move { value.to_string() },
    );
    first.add_extension(42u32);
    let mut second = first.clone();
    second.add_extension("second".to_string());
    second.add_get(
        "/second",
        |Extension(value): Extension<String>| async move { value },
    );
    let request = |path| Request::builder().uri(path).body(Body::empty()).unwrap();
    let tasks = (0..40).map(|_| {
        let router = first.clone();
        tokio::spawn(async move {
            let response = router.oneshot(request("/items/1")).await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            use product_os_http_body::BodyExt;
            assert_eq!(
                response
                    .into_body()
                    .collect()
                    .await
                    .unwrap()
                    .to_bytes()
                    .as_ref(),
                b"42"
            );
        })
    });
    for task in futures::future::join_all(tasks).await {
        task.unwrap();
    }
    assert_eq!(
        second.oneshot(request("/second")).await.unwrap().status(),
        StatusCode::OK
    );
}
