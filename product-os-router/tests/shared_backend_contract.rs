//! The same application source is exercised with each Cargo backend.
#![cfg(feature = "tower-compat")]

use product_os_http_body::BodyExt;
use product_os_router::shared::{
    Body, FromRef, FromRequestParts, HeaderMap, HeaderValue, Json, MapRequestLayer, MethodRouter,
    Path, Query, Redirect, Request, RequestBuilder, RequestParts, State, StatusCode,
};
use product_os_router::ProductOSRouter;
use serde::{Deserialize, Serialize};
use tower::ServiceExt;

#[derive(Clone)]
struct AppState {
    name: String,
}

#[derive(Clone)]
struct Name(String);

impl FromRef<AppState> for Name {
    fn from_ref(state: &AppState) -> Self {
        Self(state.name.clone())
    }
}

struct RequestHeader(String);

impl<S: Send + Sync> FromRequestParts<S> for RequestHeader {
    type Rejection = StatusCode;
    async fn from_request_parts(parts: &mut RequestParts, _: &S) -> Result<Self, Self::Rejection> {
        parts
            .headers
            .get("x-test")
            .and_then(|value| value.to_str().ok())
            .map(|value| Self(value.to_owned()))
            .ok_or(StatusCode::BAD_REQUEST)
    }
}

#[derive(Deserialize)]
struct Filter {
    q: String,
}

#[derive(Serialize, Deserialize)]
struct Output {
    name: String,
    id: u32,
    query: String,
    header: String,
}

async fn endpoint(
    State(name): State<Name>,
    Path(id): Path<u32>,
    Query(filter): Query<Filter>,
    RequestHeader(header): RequestHeader,
) -> (StatusCode, HeaderMap, Json<Output>) {
    let mut headers = HeaderMap::new();
    headers.insert("x-result", "ok".parse().unwrap());
    (
        StatusCode::CREATED,
        headers,
        Json(Output {
            name: name.0,
            id,
            query: filter.q,
            header,
        }),
    )
}

#[tokio::test]
async fn shared_routes_extractors_responses_and_state() {
    let mut router = ProductOSRouter::new_with_state(AppState { name: "app".into() });
    router.add_route("/items/:id", MethodRouter::<AppState>::new().get(endpoint));
    router.add_middleware(MapRequestLayer::new(|mut request: Request| {
        request
            .headers_mut()
            .insert("x-test", HeaderValue::from_static("middleware-value"));
        request
    }));
    router.add_route(
        "/redirect",
        MethodRouter::<AppState>::new().get(|| async { Redirect::to("/items/1") }),
    );
    let app = router.into_service();

    let response = app
        .clone()
        .oneshot(
            RequestBuilder::new()
                .uri("/items/42?q=hello")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    assert_eq!(response.headers()["x-result"], "ok");
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let output: Output = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        (
            output.name.as_str(),
            output.id,
            output.query.as_str(),
            output.header.as_str()
        ),
        ("app", 42, "hello", "middleware-value")
    );

    let response = app
        .oneshot(
            RequestBuilder::new()
                .uri("/redirect")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()["location"], "/items/1");
}

#[derive(Deserialize)]
struct Payload {
    value: u64,
}

#[tokio::test]
async fn cloned_routers_keep_independent_route_snapshots() {
    let mut original = ProductOSRouter::new();
    original.add_get("/existing", || async { "existing" });
    let mut cloned = original.clone();
    cloned.add_get("/new", || async { "new" });
    for (router, expected) in [(original, StatusCode::NOT_FOUND), (cloned, StatusCode::OK)] {
        let request = RequestBuilder::new()
            .uri("/new")
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            router
                .into_service()
                .oneshot(request)
                .await
                .unwrap()
                .status(),
            expected
        );
    }
}

#[cfg(feature = "sse")]
#[tokio::test]
async fn sse_accepts_streams_that_are_not_unpin() {
    use futures_util::StreamExt;
    use product_os_router::shared::{Event, IntoResponse, Sse};
    use std::convert::Infallible;

    async fn events() -> impl futures_util::Stream<Item = Result<Event, Infallible>> {
        futures_util::stream::iter(["one", "two"])
            .filter_map(|data| async move { Some(Ok(Event::default().data(data))) })
    }
    async fn endpoint() -> impl IntoResponse {
        Sse::new(events().await)
    }

    let mut router = ProductOSRouter::new();
    router.add_get("/events", endpoint);
    let request = RequestBuilder::new()
        .uri("/events")
        .body(Body::empty())
        .unwrap();
    let response = router.into_service().oneshot(request).await.unwrap();
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let body = std::str::from_utf8(&bytes).unwrap();
    assert!(body.contains("data: one\n\n"));
    assert!(body.contains("data: two\n\n"));
}

async fn accept_json(Json(payload): Json<Payload>) -> String {
    payload.value.to_string()
}

#[tokio::test]
async fn generated_json_and_body_limit_cases() {
    let mut router = ProductOSRouter::new();
    router.add_post("/json", accept_json);
    let app = router.into_service();
    for value in 0..128u64 {
        let body = format!(r#"{{"value":{value}}}"#);
        let request = RequestBuilder::new()
            .method("POST")
            .uri("/json")
            .header("content-type", "application/json")
            .body(Body::from(body))
            .unwrap();
        let response = app.clone().oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(body.as_ref(), value.to_string().as_bytes());
    }
    for (content_type, body, status) in [
        (
            "text/plain",
            "{}".to_owned(),
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
        ),
        ("application/json", "{".to_owned(), StatusCode::BAD_REQUEST),
        (
            "application/json",
            r#"{"value":"wrong"}"#.to_owned(),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "application/json",
            format!(
                r#"{{"value":1,"padding":"{}"}}"#,
                "a".repeat(2 * 1024 * 1024)
            ),
            StatusCode::PAYLOAD_TOO_LARGE,
        ),
    ] {
        let request = RequestBuilder::new()
            .method("POST")
            .uri("/json")
            .header("content-type", content_type)
            .body(Body::from(body))
            .unwrap();
        assert_eq!(app.clone().oneshot(request).await.unwrap().status(), status);
    }
}
