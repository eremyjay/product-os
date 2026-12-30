#![cfg(feature = "csrf")]

use product_os_router::{
    pathway::{self, RequestContext, Service, ServiceWrapper},
    shared::{Body, Request, Response},
    CsrfConfig, CsrfToken, CsrfWrapper,
};
use std::convert::Infallible;

#[tokio::test]
async fn csrf_wrapper_inserts_a_token_and_sets_the_cookie() {
    let service = CsrfWrapper::new(CsrfConfig::default()).wrap(pathway::service_fn(
        |request: Request| async move {
            let token = request
                .extensions()
                .get::<CsrfToken>()
                .expect("the wrapper inserts a token");
            assert!(token.verify(&token.authenticity_token().unwrap()).is_ok());
            Ok::<_, Infallible>(Response::new(Body::empty()))
        },
    ));
    let response = service
        .execute(Request::new(Body::empty()), &RequestContext::new())
        .await
        .unwrap();
    assert!(response.headers().contains_key("set-cookie"));
}
