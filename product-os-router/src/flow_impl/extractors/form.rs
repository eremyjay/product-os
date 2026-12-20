//! Streaming form extractor with body-size limits
//!
//! Parses `application/x-www-form-urlencoded` bodies using `serde_urlencoded`
//! directly on the collected bytes, with a configurable size limit.

use std::ops::{Deref, DerefMut};
use std::prelude::v1::*;

use serde::de::DeserializeOwned;

#[cfg(not(feature = "flow_axum_compat"))]
use super::super::core::body::{self, Body, Response};
#[cfg(not(feature = "flow_axum_compat"))]
use super::super::core::{FromRequest, IntoResponse};
#[cfg(not(feature = "flow_axum_compat"))]
use product_os_http::StatusCode;

#[cfg(feature = "flow_axum_compat")]
use axum::body::Body;
#[cfg(feature = "flow_axum_compat")]
use axum::extract::{rejection::FormRejection, FromRequest};
#[cfg(feature = "flow_axum_compat")]
use axum::http::Request;
#[cfg(feature = "flow_axum_compat")]
use axum::response::{IntoResponse, Response};

const MAX_FORM_SIZE: usize = 2 * 1024 * 1024; // 2 MB, matching the shared default

#[cfg(not(feature = "flow_axum_compat"))]
fn content_type_is_form(headers: &product_os_http::header::HeaderMap) -> bool {
    headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map_or(false, |ct| {
            ct.to_ascii_lowercase()
                .starts_with("application/x-www-form-urlencoded")
        })
}

/// Streaming form data extractor
///
/// Deserializes `application/x-www-form-urlencoded` data directly from body
/// bytes using `serde_urlencoded`, bypassing Axum's intermediate steps.
///
/// # Body Size Limit
///
/// Rejects payloads larger than 2 MB.
#[derive(Debug, Clone, Copy, Default)]
pub struct StreamingForm<T>(pub T);

impl<T> Deref for StreamingForm<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for StreamingForm<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

// ---- Flow-native rejection and impl ----

#[cfg(not(feature = "flow_axum_compat"))]
pub enum StreamingFormRejection {
    PayloadTooLarge,
    Deserialize(String),
    BodyCollectError,
    UnsupportedMediaType,
}

#[cfg(not(feature = "flow_axum_compat"))]
impl IntoResponse for StreamingFormRejection {
    fn into_response(self) -> Response {
        let (status, msg) = match &self {
            Self::PayloadTooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "Payload too large".to_string(),
            ),
            Self::Deserialize(e) => (StatusCode::BAD_REQUEST, format!("Form error: {}", e)),
            Self::BodyCollectError => (StatusCode::BAD_REQUEST, "Failed to read body".to_string()),
            Self::UnsupportedMediaType => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Expected Content-Type: application/x-www-form-urlencoded".to_string(),
            ),
        };
        product_os_http::Response::builder()
            .status(status)
            .header("content-type", "text/plain; charset=utf-8")
            .body(Body::from(msg))
            .unwrap()
    }
}

#[cfg(not(feature = "flow_axum_compat"))]
impl<T, S> FromRequest<S> for StreamingForm<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = StreamingFormRejection;

    async fn from_request(
        req: product_os_http::Request<Body>,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        if !content_type_is_form(req.headers()) {
            return Err(StreamingFormRejection::UnsupportedMediaType);
        }

        if let Some(content_length) = req
            .headers()
            .get(product_os_http::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<usize>().ok())
        {
            if content_length > MAX_FORM_SIZE {
                return Err(StreamingFormRejection::PayloadTooLarge);
            }
        }

        let bytes = body::to_bytes(req.into_body(), MAX_FORM_SIZE)
            .await
            .map_err(|_| StreamingFormRejection::PayloadTooLarge)?;

        let value = serde_urlencoded::from_bytes(&bytes)
            .map_err(|e| StreamingFormRejection::Deserialize(e.to_string()))?;
        Ok(StreamingForm(value))
    }
}

// ---- Axum compat rejection and impl ----

#[cfg(feature = "flow_axum_compat")]
pub enum StreamingFormRejection {
    Form(FormRejection),
    PayloadTooLarge,
}

#[cfg(feature = "flow_axum_compat")]
impl IntoResponse for StreamingFormRejection {
    fn into_response(self) -> Response {
        match self {
            Self::Form(r) => r.into_response(),
            Self::PayloadTooLarge => (
                axum::http::StatusCode::PAYLOAD_TOO_LARGE,
                "Payload too large",
            )
                .into_response(),
        }
    }
}

#[cfg(feature = "flow_axum_compat")]
impl From<FormRejection> for StreamingFormRejection {
    fn from(r: FormRejection) -> Self {
        Self::Form(r)
    }
}

#[cfg(feature = "flow_axum_compat")]
impl<T, S> FromRequest<S> for StreamingForm<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = StreamingFormRejection;

    async fn from_request(req: Request<Body>, state: &S) -> Result<Self, Self::Rejection> {
        if let Some(content_length) = req
            .headers()
            .get(axum::http::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<usize>().ok())
        {
            if content_length > MAX_FORM_SIZE {
                return Err(StreamingFormRejection::PayloadTooLarge);
            }
        }

        let axum::Form(value) = axum::Form::<T>::from_request(req, state)
            .await
            .map_err(StreamingFormRejection::Form)?;
        Ok(StreamingForm(value))
    }
}
