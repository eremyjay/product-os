//! Flow-native extractor traits
//!
//! These traits mirror Axum's `FromRequest` and `FromRequestParts` but are
//! defined independently so that `framework_flow` can compile without Axum.

use std::future::Future;
use std::prelude::v1::*;

use super::body::Body;
use super::response::IntoResponse;
use product_os_http::request::Parts;

/// Extract a value from request parts (headers, URI, extensions) without
/// consuming the body.
pub trait FromRequestParts<S>: Sized {
    type Rejection: IntoResponse;

    fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send;
}

/// Extract a value from a full request, potentially consuming the body.
pub trait FromRequest<S>: Sized {
    type Rejection: IntoResponse;

    fn from_request(
        req: product_os_http::Request<Body>,
        state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send;
}

/// Capture an extractor's rejection so a handler can choose its own response.
impl<S, T> FromRequestParts<S> for Result<T, T::Rejection>
where
    S: Send + Sync,
    T: FromRequestParts<S>,
{
    type Rejection = core::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Ok(T::from_request_parts(parts, state).await)
    }
}

/// Capture a body extractor's rejection without automatically rejecting the request.
impl<S, T> FromRequest<S> for Result<T, T::Rejection>
where
    S: Send + Sync,
    T: FromRequest<S>,
{
    type Rejection = core::convert::Infallible;

    async fn from_request(
        req: product_os_http::Request<Body>,
        state: &S,
    ) -> Result<Self, Self::Rejection> {
        Ok(T::from_request(req, state).await)
    }
}

impl<S: Send + Sync> FromRequest<S> for product_os_http::Request<Body> {
    type Rejection = core::convert::Infallible;

    fn from_request(
        req: product_os_http::Request<Body>,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        async move { Ok(req) }
    }
}

impl<S: Send + Sync> FromRequest<S> for String {
    type Rejection = super::body::Response;

    fn from_request(
        req: product_os_http::Request<Body>,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        async move {
            let bytes = super::body::to_bytes(req.into_body(), 2 * 1024 * 1024)
                .await
                .map_err(|_| {
                    product_os_http::Response::builder()
                        .status(product_os_http::StatusCode::PAYLOAD_TOO_LARGE)
                        .body(Body::from("body too large"))
                        .unwrap()
                })?;
            String::from_utf8(bytes.to_vec()).map_err(|_| {
                product_os_http::Response::builder()
                    .status(product_os_http::StatusCode::BAD_REQUEST)
                    .body(Body::from("invalid utf-8"))
                    .unwrap()
            })
        }
    }
}

impl<S: Send + Sync> FromRequest<S> for product_os_http_body::Bytes {
    type Rejection = super::body::Response;

    fn from_request(
        req: product_os_http::Request<Body>,
        _state: &S,
    ) -> impl Future<Output = Result<Self, Self::Rejection>> + Send {
        async move {
            super::body::to_bytes(req.into_body(), 2 * 1024 * 1024)
                .await
                .map_err(|_| {
                    product_os_http::Response::builder()
                        .status(product_os_http::StatusCode::PAYLOAD_TOO_LARGE)
                        .body(Body::from("body too large"))
                        .unwrap()
                })
        }
    }
}

impl<S: Send + Sync> FromRequestParts<S> for product_os_http::HeaderMap {
    type Rejection = core::convert::Infallible;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(parts.headers.clone())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for product_os_http::Method {
    type Rejection = core::convert::Infallible;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(parts.method.clone())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for product_os_http::Uri {
    type Rejection = core::convert::Infallible;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(parts.uri.clone())
    }
}
