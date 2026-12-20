use product_os_backend_contract::{app, AppState, Item};
use product_os_http_body::BodyExt;
use product_os_routing::backend::{Request, StatusCode};
use std::sync::atomic::Ordering;
use tower::ServiceExt;

#[tokio::test]
async fn route_contract_table() {
    let state = AppState::default();
    let service = app(state.clone()).into_service();
    struct Case {
        method: &'static str,
        uri: &'static str,
        header: bool,
        status: StatusCode,
        body: Option<&'static str>,
        calls: usize,
    }
    let cases = [
        Case {
            method: "GET",
            uri: "/items/42",
            header: true,
            status: StatusCode::CREATED,
            body: Some(r#"{"id":42,"label":"sample"}"#),
            calls: 1,
        },
        Case {
            method: "GET",
            uri: "/items/42",
            header: false,
            status: StatusCode::BAD_REQUEST,
            body: None,
            calls: 1,
        },
        Case {
            method: "GET",
            uri: "/items/no",
            header: true,
            status: StatusCode::BAD_REQUEST,
            body: None,
            calls: 1,
        },
        Case {
            method: "HEAD",
            uri: "/items/7",
            header: true,
            status: StatusCode::CREATED,
            body: Some(""),
            calls: 2,
        },
        Case {
            method: "POST",
            uri: "/items/7",
            header: true,
            status: StatusCode::METHOD_NOT_ALLOWED,
            body: None,
            calls: 2,
        },
        Case {
            method: "GET",
            uri: "/missing",
            header: false,
            status: StatusCode::NOT_FOUND,
            body: Some("missing"),
            calls: 2,
        },
    ];
    for case in cases {
        let mut request = Request::builder().method(case.method).uri(case.uri);
        if case.header {
            request = request.header("x-test", "sample");
        }
        let response = service
            .clone()
            .oneshot(
                request
                    .body(product_os_routing::shared::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            case.status,
            "{} {}",
            case.method,
            case.uri
        );
        assert_eq!(
            response.headers().get("x-contract").map(|v| v.as_bytes()),
            Some(b"present".as_slice()),
            "{} {}",
            case.method,
            case.uri
        );
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        if let Some(expected) = case.body {
            assert_eq!(
                bytes.as_ref(),
                expected.as_bytes(),
                "{} {}",
                case.method,
                case.uri
            );
        }
        assert_eq!(
            state.calls.load(Ordering::SeqCst),
            case.calls,
            "{} {}",
            case.method,
            case.uri
        );
    }
}

#[tokio::test]
async fn streamed_responses_and_sse() {
    let service = app(AppState::default()).into_service();
    for (path, expected_type, expected_body) in [
        ("/stream", None, "onetwo"),
        (
            "/events",
            Some("text/event-stream"),
            "data: one\n\ndata: two\n\n",
        ),
    ] {
        let response = service
            .clone()
            .oneshot(
                Request::builder()
                    .uri(path)
                    .body(product_os_routing::shared::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        if let Some(content_type) = expected_type {
            assert_eq!(response.headers()["content-type"], content_type);
        }
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(bytes.as_ref(), expected_body.as_bytes(), "{path}");
    }
}

#[tokio::test]
async fn typed_response_is_portable() {
    let response = app(AppState::default())
        .into_service()
        .oneshot(
            Request::builder()
                .uri("/items/9")
                .header("x-test", "label")
                .body(product_os_routing::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let item: Item = serde_json::from_slice(&bytes).unwrap();
    assert_eq!((item.id, item.label.as_str()), (9, "label"));
}
