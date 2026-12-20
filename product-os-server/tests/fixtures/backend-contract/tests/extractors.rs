use product_os_http_body::BodyExt;
use product_os_routing::backend::{
    CsrfConfig, CsrfLayer, CsrfToken, Form, FromRef, HeaderMap, Json, MethodRouter, Path,
    ProductOSRouter, Query, Redirect, Request, State, StatusCode,
};
use serde::{Deserialize, Serialize};
use tower::ServiceExt;

#[derive(Clone)]
struct StateData(String);
#[derive(Clone)]
struct Name(String);
impl FromRef<StateData> for Name {
    fn from_ref(state: &StateData) -> Self {
        Self(state.0.clone())
    }
}

#[derive(Deserialize, Serialize)]
struct Fields {
    value: String,
}

async fn read(
    State(name): State<Name>,
    Path(id): Path<u32>,
    Query(query): Query<Fields>,
) -> (StatusCode, HeaderMap, Json<Fields>) {
    let mut headers = HeaderMap::new();
    headers.insert("x-id", id.to_string().parse().unwrap());
    (
        StatusCode::OK,
        headers,
        Json(Fields {
            value: format!("{}:{}", name.0, query.value),
        }),
    )
}
async fn form(Form(fields): Form<Fields>) -> String {
    fields.value
}
async fn json(Json(fields): Json<Fields>) -> Json<Fields> {
    Json(fields)
}

#[tokio::test]
async fn extraction_and_response_contracts() {
    let mut router = ProductOSRouter::new_with_state(StateData("app".into()));
    router.add_backend_route("/read/:id", MethodRouter::new().get(read));
    router.add_backend_post("/form", form);
    router.add_backend_post("/json", json);
    router.add_backend_get("/redirect", || async { Redirect::to("/read/1") });
    let app = router.into_service();
    for (method, uri, content_type, body, status, expected) in [
        (
            "GET",
            "/read/12?value=hello",
            "",
            "",
            StatusCode::OK,
            Some(r#"{"value":"app:hello"}"#),
        ),
        (
            "POST",
            "/form",
            "application/x-www-form-urlencoded",
            "value=hello+world",
            StatusCode::OK,
            Some("hello world"),
        ),
        (
            "POST",
            "/json",
            "application/json",
            r#"{"value":"hello"}"#,
            StatusCode::OK,
            Some(r#"{"value":"hello"}"#),
        ),
        (
            "POST",
            "/json",
            "text/plain",
            "{}",
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            None,
        ),
        ("GET", "/redirect", "", "", StatusCode::SEE_OTHER, None),
    ] {
        let mut request = Request::builder().method(method).uri(uri);
        if !content_type.is_empty() {
            request = request.header("content-type", content_type);
        }
        let response = app
            .clone()
            .oneshot(
                request
                    .body(product_os_routing::shared::Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{method} {uri}");
        if uri.starts_with("/read") {
            assert_eq!(response.headers()["x-id"], "12");
        }
        if uri == "/redirect" {
            assert_eq!(response.headers()["location"], "/read/1");
        }
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        if let Some(expected) = expected {
            assert_eq!(bytes.as_ref(), expected.as_bytes(), "{method} {uri}");
        }
    }
}

async fn issue(token: CsrfToken) -> (CsrfToken, String) {
    let value = token.authenticity_token().unwrap();
    (token, value)
}
async fn verify(token: CsrfToken, headers: HeaderMap) -> StatusCode {
    match headers
        .get("x-csrf-token")
        .and_then(|value| value.to_str().ok())
    {
        Some(value) if token.verify(value).is_ok() => StatusCode::OK,
        _ => StatusCode::FORBIDDEN,
    }
}

#[tokio::test]
async fn csrf_requires_valid_cookie_and_submitted_token() {
    let mut router = ProductOSRouter::new();
    router.add_backend_get("/issue", issue);
    router.add_backend_post("/verify", verify);
    router.add_backend_middleware(CsrfLayer::new(CsrfConfig::default()));
    let app = router.into_service();
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/issue")
                .body(product_os_routing::shared::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let token = std::str::from_utf8(&bytes).unwrap();
    for (cookie, token, status) in [
        (cookie.as_str(), token, StatusCode::OK),
        (cookie.as_str(), "tampered", StatusCode::FORBIDDEN),
        ("Csrf_Token=forged", token, StatusCode::FORBIDDEN),
    ] {
        let request = Request::builder()
            .method("POST")
            .uri("/verify")
            .header("cookie", cookie)
            .header("x-csrf-token", token)
            .body(product_os_routing::shared::Body::empty())
            .unwrap();
        assert_eq!(app.clone().oneshot(request).await.unwrap().status(), status);
    }
}
