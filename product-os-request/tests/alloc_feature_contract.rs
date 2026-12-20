#![cfg(all(feature = "response", not(feature = "response_std")))]

use product_os_http::Response;
use product_os_http_body::{Bytes, Empty};
use product_os_request::ProductOSResponse;

#[test]
fn response_parts_preserve_status_and_headers() {
    let response = Response::<()>::builder()
        .status(201u16)
        .header("x-test", "value")
        .body(Empty::<Bytes>::new())
        .unwrap();
    let (parts, body) = response.into_parts();
    let wrapped = ProductOSResponse::from_parts(parts, body, "/created".into());
    assert_eq!(wrapped.status_code(), 201);
    assert_eq!(wrapped.response_url(), "/created");
    assert_eq!(wrapped.try_get_headers().unwrap()["x-test"], "value");
}

#[cfg(feature = "request")]
#[test]
fn generic_request_keeps_method_and_url() {
    use product_os_request::{Method, ProductOSRequest};
    let request = ProductOSRequest::<Empty<Bytes>>::new(Method::POST, "/submit");
    assert_eq!(request.url, "/submit");
    assert_eq!(request.method, Method::POST);
}
