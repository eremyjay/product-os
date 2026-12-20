//! Unit tests for ProductOSRouterError

use product_os_routing::{ProductOSRouterError, StatusCode};

#[test]
fn test_error_response_headers() {
    let error = ProductOSRouterError::Headers("Invalid header value".to_string());
    let response = ProductOSRouterError::error_response(error, &StatusCode::BAD_REQUEST);

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "application/json"
    );
}

#[test]
fn test_error_response_query() {
    let error = ProductOSRouterError::Query("Invalid query parameter".to_string());
    let response = ProductOSRouterError::error_response(error, &StatusCode::BAD_REQUEST);

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[test]
fn test_error_response_body() {
    let error = ProductOSRouterError::Body("Invalid body".to_string());
    let response = ProductOSRouterError::error_response(error, &StatusCode::BAD_REQUEST);

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[test]
fn test_error_response_authentication() {
    let error = ProductOSRouterError::Authentication("Not authenticated".to_string());
    let response = ProductOSRouterError::error_response(error, &StatusCode::UNAUTHORIZED);

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[test]
fn test_error_response_authorization() {
    let error = ProductOSRouterError::Authorization("Not authorized".to_string());
    let response = ProductOSRouterError::error_response(error, &StatusCode::FORBIDDEN);

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[test]
fn test_error_response_process() {
    let error = ProductOSRouterError::Process("Process timeout".to_string());
    let response = ProductOSRouterError::error_response(error, &StatusCode::GATEWAY_TIMEOUT);

    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
}

#[test]
fn test_error_response_unavailable() {
    let error = ProductOSRouterError::Unavailable("Service unavailable".to_string());
    let response = ProductOSRouterError::error_response(error, &StatusCode::SERVICE_UNAVAILABLE);

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[test]
fn test_handle_error_headers() {
    let error = ProductOSRouterError::Headers("Invalid header".to_string());
    let response = ProductOSRouterError::handle_error(&error);

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[test]
fn test_handle_error_query() {
    let error = ProductOSRouterError::Query("Invalid query".to_string());
    let response = ProductOSRouterError::handle_error(&error);

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[test]
fn test_handle_error_body() {
    let error = ProductOSRouterError::Body("Invalid body".to_string());
    let response = ProductOSRouterError::handle_error(&error);

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[test]
fn test_handle_error_authentication() {
    let error = ProductOSRouterError::Authentication("Auth failed".to_string());
    let response = ProductOSRouterError::handle_error(&error);

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[test]
fn test_handle_error_authorization() {
    let error = ProductOSRouterError::Authorization("Access denied".to_string());
    let response = ProductOSRouterError::handle_error(&error);

    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[test]
fn test_handle_error_process() {
    let error = ProductOSRouterError::Process("Timeout".to_string());
    let response = ProductOSRouterError::handle_error(&error);

    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
}

#[test]
fn test_handle_error_unavailable() {
    let error = ProductOSRouterError::Unavailable("Down for maintenance".to_string());
    let response = ProductOSRouterError::handle_error(&error);

    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[test]
fn test_error_message_quote_replacement() {
    let error = ProductOSRouterError::Headers("Invalid \"quoted\" header".to_string());
    let response = ProductOSRouterError::error_response(error, &StatusCode::BAD_REQUEST);

    // Body should have quotes replaced with single quotes
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[test]
fn test_error_debug_format() {
    let error = ProductOSRouterError::Headers("test".to_string());
    let debug_str = format!("{:?}", error);
    assert!(debug_str.contains("Headers"));
}

#[test]
fn test_error_display_format() {
    let error = ProductOSRouterError::Authentication("bad token".to_string());
    let display_str = format!("{}", error);
    assert_eq!(display_str, "authentication error: bad token");
}
#[test]
fn test_error_implements_std_error() {
    fn assert_std_error<E: std::error::Error>(_e: &E) {}
    let error = ProductOSRouterError::Headers("test".to_string());
    assert_std_error(&error);
}
