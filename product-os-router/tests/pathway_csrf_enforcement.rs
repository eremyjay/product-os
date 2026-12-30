#![cfg(all(feature = "csrf", not(feature = "tower-compat")))]

use product_os_http_body::BodyExt;
use product_os_router::{
    pathway::{self, RequestContext, Service, ServiceWrapper},
    shared::{Body, Request, Response},
    CsrfConfig, CsrfToken, CsrfWrapper, ProductOSRouter, StatusCode,
};
use std::{convert::Infallible, future::ready};

#[tokio::test]
async fn pathway_csrf_wrapper_prepares_a_token_without_compatibility() {
    let service =
        CsrfWrapper::new(CsrfConfig::default()).wrap(pathway::service_fn(|request: Request| {
            let token = request.extensions().get::<CsrfToken>().unwrap();
            let valid = token.authenticity_token().unwrap();
            assert!(token.verify(&valid).is_ok());
            assert!(token.verify("invalid").is_err());
            ready(Ok::<_, Infallible>(Response::new(Body::empty())))
        }));
    assert_eq!(
        service
            .execute(Request::new(Body::empty()), &RequestContext::new())
            .await
            .unwrap()
            .status(),
        200
    );
}

#[tokio::test]
async fn pathway_router_csrf_rejects_invalid_submissions() {
    let mut router = ProductOSRouter::new();
    router.add_pathway_wrapper(CsrfWrapper::new(CsrfConfig::default()), |_: &Request| {
        RequestContext::new()
    });
    router.add_pathway_service(
        "/token",
        pathway::service_fn(|request: Request| async move {
            let token = request
                .extensions()
                .get::<CsrfToken>()
                .expect("Pathway CSRF wrapper inserts a token");
            let form = token.authenticity_token().unwrap();
            let mut response = Response::new(Body::from(form));
            token.append_cookie(response.headers_mut());
            Ok::<_, Infallible>(response)
        }),
        |_: &Request| RequestContext::new(),
    );
    router.add_pathway_service(
        "/submit",
        pathway::service_fn(|request: Request| async move {
            let token = request
                .extensions()
                .get::<CsrfToken>()
                .expect("Pathway CSRF wrapper inserts a token");
            let submitted = request
                .headers()
                .get("x-csrf-token")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default();
            let status = if token.verify(submitted).is_ok() {
                StatusCode::OK
            } else {
                StatusCode::FORBIDDEN
            };
            let mut response = Response::new(Body::empty());
            *response.status_mut() = status;
            Ok::<_, Infallible>(response)
        }),
        |_: &Request| RequestContext::new(),
    );

    let context = RequestContext::new();
    let mut token_request = Request::new(Body::empty());
    *token_request.uri_mut() = "/token".parse().unwrap();
    let token_response = router.execute(token_request, &context).await.unwrap();
    let cookie = token_response.headers()["set-cookie"]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let form = String::from_utf8(
        token_response
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes()
            .to_vec(),
    )
    .unwrap();

    let submit = |cookie: &str, token: &str| {
        let mut request = Request::new(Body::empty());
        *request.method_mut() = "POST".parse().unwrap();
        *request.uri_mut() = "/submit".parse().unwrap();
        request
            .headers_mut()
            .insert("cookie", cookie.parse().unwrap());
        request
            .headers_mut()
            .insert("x-csrf-token", token.parse().unwrap());
        request
    };
    assert_eq!(
        router
            .execute(submit(&cookie, &form), &context)
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        router
            .execute(submit(&cookie, "tampered"), &context)
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        router
            .execute(submit("Csrf_Token=forged", &form), &context)
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
}
