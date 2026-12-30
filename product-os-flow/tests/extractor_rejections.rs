#![cfg(feature = "tower-compat")]

use product_os_flow::flow_impl::extractors::{
    json::StreamingJsonRejection, path::FlowPathRejection,
};
use product_os_flow::{Body, Json, Path, Request, Router, StatusCode};
use product_os_http_body::BodyExt;
use serde::Deserialize;
use tower::ServiceExt;

#[derive(Deserialize)]
struct Input {
    value: u64,
}

#[tokio::test]
async fn handlers_can_handle_path_and_body_rejections() {
    let mut router = Router::new();
    router.add_get(
        "/items/{id}",
        |result: Result<Path<u64>, FlowPathRejection>| async move {
            match result {
                Ok(Path(id)) => (StatusCode::OK, id.to_string()),
                Err(_) => (StatusCode::IM_A_TEAPOT, "bad path".to_string()),
            }
        },
    );
    router.add_post(
        "/combined/{id}",
        |path: Result<Path<u64>, FlowPathRejection>, Json(input): Json<Input>| async move {
            match path {
                Ok(Path(id)) => (StatusCode::OK, (id + input.value).to_string()),
                Err(_) => (StatusCode::IM_A_TEAPOT, "bad path".to_string()),
            }
        },
    );
    router.add_post(
        "/items",
        |result: Result<Json<Input>, StreamingJsonRejection>| async move {
            match result {
                Ok(Json(input)) => (StatusCode::OK, input.value.to_string()),
                Err(_) => (StatusCode::IM_A_TEAPOT, "bad body".to_string()),
            }
        },
    );
    for (method, uri, content_type, body, status, expected) in [
        ("GET", "/items/42", "", "", StatusCode::OK, "42"),
        (
            "GET",
            "/items/nope",
            "",
            "",
            StatusCode::IM_A_TEAPOT,
            "bad path",
        ),
        (
            "POST",
            "/items",
            "application/json",
            "{\"value\":42}",
            StatusCode::OK,
            "42",
        ),
        (
            "POST",
            "/items",
            "application/json",
            "{",
            StatusCode::IM_A_TEAPOT,
            "bad body",
        ),
        (
            "POST",
            "/items",
            "text/plain",
            "{}",
            StatusCode::IM_A_TEAPOT,
            "bad body",
        ),
    ] {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", content_type)
            .body(Body::from(body))
            .unwrap();
        let response = router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), status);
        assert_eq!(
            response
                .into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .as_ref(),
            expected.as_bytes()
        );
    }
    for (uri, expected_status) in [
        ("/combined/2", StatusCode::OK),
        ("/combined/no", StatusCode::IM_A_TEAPOT),
    ] {
        let request = Request::builder()
            .method("POST")
            .uri(uri)
            .header("content-type", "application/json")
            .body(Body::from("{\"value\":3}"))
            .unwrap();
        assert_eq!(
            router.clone().oneshot(request).await.unwrap().status(),
            expected_status
        );
    }
}
