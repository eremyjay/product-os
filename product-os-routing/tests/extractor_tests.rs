//! Unit tests for RequestMethod extractor

use product_os_routing::{
    shared::{FromRequestParts, RequestBuilder},
    Method, RequestMethod,
};

#[tokio::test]
async fn test_request_method_get() {
    let req = RequestBuilder::default()
        .method("GET")
        .uri("/test")
        .body(())
        .unwrap();

    let (mut parts, _) = req.into_parts();
    let result = RequestMethod::from_request_parts(&mut parts, &()).await;

    assert!(result.is_ok());
    let RequestMethod(method) = result.unwrap();
    assert!(matches!(method, Method::GET));
}

#[tokio::test]
async fn test_request_method_post() {
    let req = RequestBuilder::default()
        .method("POST")
        .uri("/test")
        .body(())
        .unwrap();

    let (mut parts, _) = req.into_parts();
    let result = RequestMethod::from_request_parts(&mut parts, &()).await;

    assert!(result.is_ok());
    let RequestMethod(method) = result.unwrap();
    assert!(matches!(method, Method::POST));
}

#[tokio::test]
async fn test_request_method_put() {
    let req = RequestBuilder::default()
        .method("PUT")
        .uri("/test")
        .body(())
        .unwrap();

    let (mut parts, _) = req.into_parts();
    let result = RequestMethod::from_request_parts(&mut parts, &()).await;

    assert!(result.is_ok());
    let RequestMethod(method) = result.unwrap();
    assert!(matches!(method, Method::PUT));
}

#[tokio::test]
async fn test_request_method_patch() {
    let req = RequestBuilder::default()
        .method("PATCH")
        .uri("/test")
        .body(())
        .unwrap();

    let (mut parts, _) = req.into_parts();
    let result = RequestMethod::from_request_parts(&mut parts, &()).await;

    assert!(result.is_ok());
    let RequestMethod(method) = result.unwrap();
    assert!(matches!(method, Method::PATCH));
}

#[tokio::test]
async fn test_request_method_delete() {
    let req = RequestBuilder::default()
        .method("DELETE")
        .uri("/test")
        .body(())
        .unwrap();

    let (mut parts, _) = req.into_parts();
    let result = RequestMethod::from_request_parts(&mut parts, &()).await;

    assert!(result.is_ok());
    let RequestMethod(method) = result.unwrap();
    assert!(matches!(method, Method::DELETE));
}

#[tokio::test]
async fn test_request_method_head() {
    let req = RequestBuilder::default()
        .method("HEAD")
        .uri("/test")
        .body(())
        .unwrap();

    let (mut parts, _) = req.into_parts();
    let result = RequestMethod::from_request_parts(&mut parts, &()).await;

    assert!(result.is_ok());
    let RequestMethod(method) = result.unwrap();
    assert!(matches!(method, Method::HEAD));
}

#[tokio::test]
async fn test_request_method_options() {
    let req = RequestBuilder::default()
        .method("OPTIONS")
        .uri("/test")
        .body(())
        .unwrap();

    let (mut parts, _) = req.into_parts();
    let result = RequestMethod::from_request_parts(&mut parts, &()).await;

    assert!(result.is_ok());
    let RequestMethod(method) = result.unwrap();
    assert!(matches!(method, Method::OPTIONS));
}

#[tokio::test]
async fn test_request_method_trace() {
    let req = RequestBuilder::default()
        .method("TRACE")
        .uri("/test")
        .body(())
        .unwrap();

    let (mut parts, _) = req.into_parts();
    let result = RequestMethod::from_request_parts(&mut parts, &()).await;

    assert!(result.is_ok());
    let RequestMethod(method) = result.unwrap();
    assert!(matches!(method, Method::TRACE));
}

#[tokio::test]
async fn test_request_method_connect() {
    let req = RequestBuilder::default()
        .method("CONNECT")
        .uri("/test")
        .body(())
        .unwrap();

    let (mut parts, _) = req.into_parts();
    let result = RequestMethod::from_request_parts(&mut parts, &()).await;

    assert!(result.is_ok());
    let RequestMethod(method) = result.unwrap();
    assert!(matches!(method, Method::CONNECT));
}

#[tokio::test]
async fn test_request_method_debug() {
    let req = RequestBuilder::default()
        .method("GET")
        .uri("/test")
        .body(())
        .unwrap();

    let (mut parts, _) = req.into_parts();
    let result = RequestMethod::from_request_parts(&mut parts, &()).await;

    assert!(result.is_ok());
    let method = result.unwrap();
    let debug_str = format!("{:?}", method);
    assert!(debug_str.contains("RequestMethod"));
}

#[tokio::test]
async fn test_request_method_clone() {
    let req = RequestBuilder::default()
        .method("GET")
        .uri("/test")
        .body(())
        .unwrap();

    let (mut parts, _) = req.into_parts();
    let result = RequestMethod::from_request_parts(&mut parts, &()).await;

    assert!(result.is_ok());
    let method = result.unwrap();
    let _cloned = method.clone();
    // Should not panic
}
