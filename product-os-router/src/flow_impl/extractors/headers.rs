//! Headers extractor for zero-copy header access

use std::ops::{Deref, DerefMut};
use std::prelude::v1::*;

#[cfg(not(feature = "flow_axum_compat"))]
use super::super::core::body::Response;
#[cfg(not(feature = "flow_axum_compat"))]
use super::super::core::{FromRequestParts, IntoResponse};
#[cfg(not(feature = "flow_axum_compat"))]
use product_os_http::request::Parts;
#[cfg(not(feature = "flow_axum_compat"))]
use product_os_http::StatusCode;

#[cfg(feature = "flow_axum_compat")]
use axum::extract::FromRequestParts;
#[cfg(feature = "flow_axum_compat")]
use axum::http::request::Parts;
#[cfg(feature = "flow_axum_compat")]
use axum_extra::TypedHeader;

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

#[cfg(not(feature = "flow_axum_compat"))]
#[derive(Debug)]
pub enum FlowHeadersRejection {
    Missing,
}

#[cfg(not(feature = "flow_axum_compat"))]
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

#[cfg(not(feature = "flow_axum_compat"))]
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

#[cfg(feature = "flow_axum_compat")]
impl<T, S> FromRequestParts<S> for Headers<T>
where
    T: axum_extra::headers::Header,
    S: Send + Sync,
{
    type Rejection = axum_extra::typed_header::TypedHeaderRejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match TypedHeader::<T>::from_request_parts(parts, state).await {
            Ok(TypedHeader(value)) => Ok(Headers(value)),
            Err(rejection) => Err(rejection),
        }
    }
}
