//! JSON extractor with optional SIMD-accelerated parsing
//!
//! When the `simd-json` feature is enabled, uses `simd_json::from_slice`
//! for faster deserialization. Otherwise uses `serde_json` directly.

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
use axum::extract::{rejection::JsonRejection, FromRequest};
#[cfg(feature = "flow_axum_compat")]
use axum::http::Request;
#[cfg(feature = "flow_axum_compat")]
use axum::response::{IntoResponse, Response};

const MAX_BODY_SIZE: usize = 2 * 1024 * 1024; // 2 MB default limit

#[cfg(not(feature = "flow_axum_compat"))]
fn content_type_is_json(headers: &product_os_http::header::HeaderMap) -> bool {
    headers
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map_or(false, |ct| {
            let media_type = ct
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            media_type == "application/json"
                || media_type
                    .strip_prefix("application/")
                    .is_some_and(|subtype| {
                        subtype.len() > "+json".len() && subtype.ends_with("+json")
                    })
        })
}

/// JSON extractor with SIMD-accelerated parsing
///
/// Uses `simd-json` when the feature is enabled for ~2x faster JSON
/// deserialization. Falls back to `serde_json` otherwise.
///
/// # Body Size Limit
///
/// Rejects payloads larger than 2 MB by default.
#[derive(Debug, Clone, Copy, Default)]
pub struct StreamingJson<T>(pub T);

impl<T> Deref for StreamingJson<T> {
    type Target = T;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for StreamingJson<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

// ---- Flow-native IntoResponse for StreamingJson (response serialization) ----

#[cfg(not(feature = "flow_axum_compat"))]
impl<T: serde::Serialize> IntoResponse for StreamingJson<T> {
    fn into_response(self) -> Response {
        match serde_json::to_vec(&self.0) {
            Ok(bytes) => product_os_http::Response::builder()
                .status(StatusCode::OK)
                .header("content-type", "application/json")
                .body(Body::from(bytes))
                .unwrap(),
            Err(e) => product_os_http::Response::builder()
                .status(StatusCode::INTERNAL_SERVER_ERROR)
                .header("content-type", "text/plain; charset=utf-8")
                .body(Body::from(format!("JSON serialization error: {}", e)))
                .unwrap(),
        }
    }
}

// ---- Flow-native rejection and impls ----

#[cfg(not(feature = "flow_axum_compat"))]
pub enum StreamingJsonRejection {
    PayloadTooLarge,
    DeserializeError(String),
    DeserializeDataError(String),
    BodyCollectError,
    UnsupportedMediaType,
    #[cfg(feature = "simd-json")]
    SimdJsonError(String),
}

#[cfg(not(feature = "flow_axum_compat"))]
impl IntoResponse for StreamingJsonRejection {
    fn into_response(self) -> Response {
        let (status, msg) = match &self {
            Self::PayloadTooLarge => (
                StatusCode::PAYLOAD_TOO_LARGE,
                "Payload too large".to_string(),
            ),
            Self::DeserializeError(e) => (StatusCode::BAD_REQUEST, format!("JSON error: {}", e)),
            Self::DeserializeDataError(e) => (
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("JSON error: {}", e),
            ),
            Self::BodyCollectError => (StatusCode::BAD_REQUEST, "Failed to read body".to_string()),
            Self::UnsupportedMediaType => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "Expected Content-Type: application/json".to_string(),
            ),
            #[cfg(feature = "simd-json")]
            Self::SimdJsonError(e) => (StatusCode::BAD_REQUEST, format!("JSON error: {}", e)),
        };
        product_os_http::Response::builder()
            .status(status)
            .header("content-type", "text/plain; charset=utf-8")
            .body(Body::from(msg))
            .unwrap()
    }
}

#[cfg(all(feature = "simd-json", not(feature = "flow_axum_compat")))]
impl<T, S> FromRequest<S> for StreamingJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = StreamingJsonRejection;

    async fn from_request(
        req: product_os_http::Request<Body>,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        if !content_type_is_json(req.headers()) {
            return Err(StreamingJsonRejection::UnsupportedMediaType);
        }

        let bytes = body::to_bytes(req.into_body(), MAX_BODY_SIZE)
            .await
            .map_err(|_| StreamingJsonRejection::PayloadTooLarge)?;

        let mut data = bytes.to_vec();
        let value: T = match simd_json::from_slice(&mut data) {
            Ok(value) => value,
            Err(error) => {
                // Preserve the distinction between malformed JSON and a valid
                // document that cannot be deserialized into the requested type.
                if let Err(error) = serde_json::from_slice::<T>(&bytes) {
                    if error.is_data() {
                        return Err(StreamingJsonRejection::DeserializeDataError(
                            error.to_string(),
                        ));
                    }
                }
                return Err(StreamingJsonRejection::SimdJsonError(error.to_string()));
            }
        };
        Ok(StreamingJson(value))
    }
}

#[cfg(all(not(feature = "simd-json"), not(feature = "flow_axum_compat")))]
impl<T, S> FromRequest<S> for StreamingJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = StreamingJsonRejection;

    async fn from_request(
        req: product_os_http::Request<Body>,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        if !content_type_is_json(req.headers()) {
            return Err(StreamingJsonRejection::UnsupportedMediaType);
        }

        let bytes = body::to_bytes(req.into_body(), MAX_BODY_SIZE)
            .await
            .map_err(|_| StreamingJsonRejection::PayloadTooLarge)?;

        let value: T = serde_json::from_slice(&bytes).map_err(|error| {
            if error.is_data() {
                StreamingJsonRejection::DeserializeDataError(error.to_string())
            } else {
                StreamingJsonRejection::DeserializeError(error.to_string())
            }
        })?;
        Ok(StreamingJson(value))
    }
}

#[cfg(feature = "flow_axum_compat")]
impl<T: serde::Serialize> IntoResponse for StreamingJson<T> {
    fn into_response(self) -> Response {
        axum::Json(self.0).into_response()
    }
}

// ---- Axum compat rejection and impls ----

#[cfg(feature = "flow_axum_compat")]
pub enum StreamingJsonRejection {
    Json(JsonRejection),
    PayloadTooLarge,
    #[cfg(feature = "simd-json")]
    SimdJsonError(String),
}

#[cfg(feature = "flow_axum_compat")]
impl IntoResponse for StreamingJsonRejection {
    fn into_response(self) -> Response {
        match self {
            Self::Json(r) => r.into_response(),
            Self::PayloadTooLarge => (
                axum::http::StatusCode::PAYLOAD_TOO_LARGE,
                "Payload too large",
            )
                .into_response(),
            #[cfg(feature = "simd-json")]
            Self::SimdJsonError(msg) => (axum::http::StatusCode::BAD_REQUEST, msg).into_response(),
        }
    }
}

#[cfg(feature = "flow_axum_compat")]
impl From<JsonRejection> for StreamingJsonRejection {
    fn from(r: JsonRejection) -> Self {
        Self::Json(r)
    }
}

#[cfg(all(feature = "simd-json", feature = "flow_axum_compat"))]
impl<T, S> FromRequest<S> for StreamingJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = StreamingJsonRejection;

    async fn from_request(req: Request<Body>, _state: &S) -> Result<Self, Self::Rejection> {
        use axum::body::to_bytes;

        let bytes = to_bytes(req.into_body(), MAX_BODY_SIZE)
            .await
            .map_err(|_| StreamingJsonRejection::PayloadTooLarge)?;

        let mut data = bytes.to_vec();
        let value: T = simd_json::from_slice(&mut data)
            .map_err(|e| StreamingJsonRejection::SimdJsonError(e.to_string()))?;
        Ok(StreamingJson(value))
    }
}

#[cfg(all(not(feature = "simd-json"), feature = "flow_axum_compat"))]
impl<T, S> FromRequest<S> for StreamingJson<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = StreamingJsonRejection;

    async fn from_request(req: Request<Body>, state: &S) -> Result<Self, Self::Rejection> {
        let axum::Json(value) = axum::Json::<T>::from_request(req, state).await?;
        Ok(StreamingJson(value))
    }
}
