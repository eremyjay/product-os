//! Flow-native `IntoResponse` trait and implementations
//!
//! Provides the `IntoResponse` trait and common implementations so that
//! `framework_flow` does not depend on Axum for response conversion.

use std::prelude::v1::*;

use super::body::{Body, Response};
use product_os_http::header::HeaderMap;
use product_os_http::StatusCode;

/// Convert a type into an HTTP response.
pub trait IntoResponse {
    fn into_response(self) -> Response;
}

impl IntoResponse for Response {
    fn into_response(self) -> Response {
        self
    }
}

impl IntoResponse for () {
    fn into_response(self) -> Response {
        product_os_http::Response::builder()
            .status(StatusCode::OK)
            .body(Body::empty())
            .unwrap()
    }
}

impl IntoResponse for &'static str {
    fn into_response(self) -> Response {
        product_os_http::Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "text/plain; charset=utf-8")
            .body(Body::from(self))
            .unwrap()
    }
}

impl IntoResponse for String {
    fn into_response(self) -> Response {
        product_os_http::Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "text/plain; charset=utf-8")
            .body(Body::from(self))
            .unwrap()
    }
}

impl IntoResponse for StatusCode {
    fn into_response(self) -> Response {
        product_os_http::Response::builder()
            .status(self)
            .body(Body::empty())
            .unwrap()
    }
}

impl<R: IntoResponse> IntoResponse for (StatusCode, HeaderMap, R) {
    fn into_response(self) -> Response {
        let (status, headers, body) = self;
        let mut response = body.into_response();
        *response.status_mut() = status;
        response.headers_mut().extend(headers);
        response
    }
}

impl<R: IntoResponse> IntoResponse for (HeaderMap, R) {
    fn into_response(self) -> Response {
        let mut response = self.1.into_response();
        response.headers_mut().extend(self.0);
        response
    }
}

/// An HTTP redirect with a Location header.
pub struct Redirect {
    status: StatusCode,
    location: std::string::String,
}

impl Redirect {
    fn new(status: StatusCode, location: &str) -> Self {
        Self {
            status,
            location: location.into(),
        }
    }
    pub fn to(location: &str) -> Self {
        Self::new(StatusCode::SEE_OTHER, location)
    }
    pub fn temporary(location: &str) -> Self {
        Self::new(StatusCode::TEMPORARY_REDIRECT, location)
    }
    pub fn permanent(location: &str) -> Self {
        Self::new(StatusCode::PERMANENT_REDIRECT, location)
    }
    pub fn status_code(&self) -> StatusCode {
        self.status
    }
    pub fn location(&self) -> &str {
        &self.location
    }
}

impl IntoResponse for Redirect {
    fn into_response(self) -> Response {
        match product_os_http::HeaderValue::from_str(&self.location) {
            Ok(location) => product_os_http::Response::builder()
                .status(self.status)
                .header("location", location)
                .body(Body::empty())
                .unwrap(),
            Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }
}

impl<T, E> IntoResponse for Result<T, E>
where
    T: IntoResponse,
    E: IntoResponse,
{
    fn into_response(self) -> Response {
        match self {
            Ok(v) => v.into_response(),
            Err(e) => e.into_response(),
        }
    }
}

impl IntoResponse for std::convert::Infallible {
    fn into_response(self) -> Response {
        match self {}
    }
}

impl IntoResponse for product_os_http_body::Bytes {
    fn into_response(self) -> Response {
        product_os_http::Response::builder()
            .status(StatusCode::OK)
            .header("content-type", "application/octet-stream")
            .body(Body::new(self))
            .unwrap()
    }
}

impl IntoResponse for Vec<u8> {
    fn into_response(self) -> Response {
        product_os_http_body::Bytes::from(self).into_response()
    }
}

impl IntoResponse for &'static [u8] {
    fn into_response(self) -> Response {
        product_os_http_body::Bytes::from_static(self).into_response()
    }
}

impl IntoResponse for std::borrow::Cow<'static, str> {
    fn into_response(self) -> Response {
        match self {
            std::borrow::Cow::Borrowed(s) => s.into_response(),
            std::borrow::Cow::Owned(s) => s.into_response(),
        }
    }
}

impl IntoResponse for std::borrow::Cow<'static, [u8]> {
    fn into_response(self) -> Response {
        match self {
            std::borrow::Cow::Borrowed(s) => s.into_response(),
            std::borrow::Cow::Owned(s) => s.into_response(),
        }
    }
}

impl<R: IntoResponse> IntoResponse for (StatusCode, R) {
    fn into_response(self) -> Response {
        let mut resp = self.1.into_response();
        *resp.status_mut() = self.0;
        resp
    }
}

impl IntoResponse for HeaderMap {
    fn into_response(self) -> Response {
        let mut resp = product_os_http::Response::builder()
            .status(StatusCode::OK)
            .body(Body::empty())
            .unwrap();
        *resp.headers_mut() = self;
        resp
    }
}
