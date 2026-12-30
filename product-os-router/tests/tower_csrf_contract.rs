#![cfg(feature = "tower-csrf")]

use product_os_http_body::BodyExt;
use product_os_router::{
    shared::{Body, HeaderMap, RequestBuilder, StatusCode},
    CsrfConfig, CsrfToken, CsrfWrapper, ProductOSRouter,
};
use tower::ServiceExt;

async fn issue(token: CsrfToken) -> (StatusCode, CsrfToken, String) {
    let form = token.authenticity_token().unwrap();
    (StatusCode::CREATED, token, form)
}

async fn submit(token: CsrfToken, headers: HeaderMap) -> StatusCode {
    match headers.get("x-csrf-token").and_then(|v| v.to_str().ok()) {
        Some(form) if token.verify(form).is_ok() => StatusCode::OK,
        _ => StatusCode::FORBIDDEN,
    }
}

#[tokio::test]
async fn encrypted_cookie_round_trip_and_tampering() {
    let mut router = ProductOSRouter::new();
    router.add_middleware(CsrfWrapper::new(CsrfConfig::default()));
    router.add_get("/form", issue);
    router.add_post("/submit", submit);
    let app = router.into_service();

    let response = app
        .clone()
        .oneshot(
            RequestBuilder::new()
                .uri("/form")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let cookie = response
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let form = std::str::from_utf8(&bytes).unwrap();
    for (cookie, form, expected) in [
        (cookie.as_str(), form, StatusCode::OK),
        (cookie.as_str(), "tampered", StatusCode::FORBIDDEN),
        ("Csrf_Token=forged", form, StatusCode::FORBIDDEN),
        ("", form, StatusCode::FORBIDDEN),
    ] {
        let request = RequestBuilder::new()
            .method("POST")
            .uri("/submit")
            .header("cookie", cookie)
            .header("x-csrf-token", form)
            .body(Body::empty())
            .unwrap();
        assert_eq!(
            app.clone().oneshot(request).await.unwrap().status(),
            expected
        );
    }
}
