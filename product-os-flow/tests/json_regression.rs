#![cfg(feature = "tower-compat")]

use product_os_flow::{Body, Json, Request, Router, StatusCode};
use serde::Deserialize;
use tower::ServiceExt;

#[derive(Deserialize)]
struct Input {
    value: u32,
}

async fn request(content_type: Option<&str>, body: String) -> StatusCode {
    let mut router = Router::new();
    router.add_post("/", |Json(input): Json<Input>| async move {
        input.value.to_string()
    });
    let mut builder = Request::builder().method("POST").uri("/");
    if let Some(content_type) = content_type {
        builder = builder.header("content-type", content_type);
    }
    router
        .oneshot(builder.body(Body::from(body)).unwrap())
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn json_handler_accepts_json_and_rejects_invalid_requests() {
    assert_eq!(
        request(
            Some("application/json; charset=utf-8"),
            "{\"value\":42}".into()
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        request(Some("application/problem+json"), "{\"value\":42}".into()).await,
        StatusCode::OK
    );
    assert_eq!(
        request(None, "{}".into()).await,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    assert_eq!(
        request(Some("text/plain"), "{}".into()).await,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    assert_eq!(
        request(Some("application/json"), "{".into()).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        request(Some("application/json"), "{\"value\":\"no\"}".into()).await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        request(Some("application/json"), " ".repeat(2 * 1024 * 1024 + 1)).await,
        StatusCode::PAYLOAD_TOO_LARGE
    );
}
