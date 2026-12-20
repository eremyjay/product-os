//! Headers extractor for zero-copy header access

use std::ops::{Deref, DerefMut};
use std::prelude::v1::*;

use super::super::core::body::Response;
use super::super::core::{FromRequestParts, IntoResponse};
use product_os_http::request::Parts;
use product_os_http::StatusCode;

/// Zero-copy headers extractor
///
/// Provides efficient header extraction using typed headers.
#[derive(Debug, Clone, Copy, Default)]
pub struct Headers<T>(pub T);

impl<T> Deref for Headers<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for Headers<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

// --- Flow-native implementation ---

#[derive(Debug)]
pub enum FlowHeadersRejection {
    Missing,
}

impl IntoResponse for FlowHeadersRejection {
    fn into_response(self) -> Response {
        product_os_http::Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .header("content-type", "text/plain; charset=utf-8")
            .body(super::super::core::body::Body::from(
                "Missing required header",
            ))
            .unwrap()
    }
}

impl<T, S> FromRequestParts<S> for Headers<T>
where
    T: headers::Header,
    S: Send + Sync,
{
    type Rejection = FlowHeadersRejection;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        use headers::HeaderMapExt;
        parts
            .headers
            .typed_get::<T>()
            .ok_or(FlowHeadersRejection::Missing)
            .map(Headers)
    }
}

// --- Axum compat implementation ---
