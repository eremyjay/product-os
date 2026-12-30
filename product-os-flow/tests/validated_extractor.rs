#![cfg(feature = "tower-compat")]
#![cfg(feature = "validation")]
use product_os_flow::{Body, Request, Router, StatusCode, Validated};
use serde::Deserialize;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tower::ServiceExt;
use validator::{Validate, ValidationError, ValidationErrors};

#[derive(Deserialize)]
struct Input {
    value: u32,
}
impl Validate for Input {
    fn validate(&self) -> Result<(), ValidationErrors> {
        if self.value > 0 {
            Ok(())
        } else {
            let mut errors = ValidationErrors::new();
            errors.add("value", ValidationError::new("positive"));
            Err(errors)
        }
    }
}
#[tokio::test]
async fn validated_handler_checks_json_and_prevents_invalid_inputs() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler_calls = calls.clone();
    let mut router = Router::new();
    router.add_post("/", move |Validated(input): Validated<Input>| {
        let calls = handler_calls.clone();
        async move {
            calls.fetch_add(1, Ordering::Relaxed);
            input.value.to_string()
        }
    });
    for (content_type, body, expected) in [
        ("application/json", "{\"value\":1}", StatusCode::OK),
        ("application/json", "{\"value\":0}", StatusCode::BAD_REQUEST),
        (
            "text/plain",
            "{\"value\":1}",
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
        ("application/json", "{", StatusCode::BAD_REQUEST),
        (
            "application/json",
            "{\"value\":\"x\"}",
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let request = Request::builder()
            .method("POST")
            .uri("/")
            .header("content-type", content_type)
            .body(Body::from(body))
            .unwrap();
        assert_eq!(
            router.clone().oneshot(request).await.unwrap().status(),
            expected
        );
    }
    let request = Request::builder()
        .method("POST")
        .uri("/")
        .header("content-type", "application/json")
        .body(Body::from(" ".repeat(2 * 1024 * 1024 + 1)))
        .unwrap();
    assert_eq!(
        router.oneshot(request).await.unwrap().status(),
        StatusCode::PAYLOAD_TOO_LARGE
    );
    assert_eq!(calls.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn validated_rejection_can_be_handled_by_the_handler() {
    use product_os_flow::ValidationRejection;
    let mut router = Router::new();
    router.add_post(
        "/",
        |input: Result<Validated<Input>, ValidationRejection>| async move {
            match input {
                Ok(_) => StatusCode::OK,
                Err(_) => StatusCode::IM_A_TEAPOT,
            }
        },
    );
    let request = Request::builder()
        .method("POST")
        .uri("/")
        .header("content-type", "application/json")
        .body(Body::from("{\"value\":0}"))
        .unwrap();
    assert_eq!(
        router.oneshot(request).await.unwrap().status(),
        StatusCode::IM_A_TEAPOT
    );
}
