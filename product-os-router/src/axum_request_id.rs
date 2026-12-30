//! Request ID extractor for the `framework-axum` feature.
//!
//! Standalone version that implements `axum::extract::FromRequestParts`.

use std::prelude::v1::*;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::extract::FromRequestParts;
use axum::http::request::Parts;

static REQUEST_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Request ID extractor.
///
/// Extracts a unique request ID from the `x-request-id` header, or generates
/// one using a monotonic counter.
pub struct RequestId(pub String);

impl<S> FromRequestParts<S> for RequestId
where
    S: Send + Sync,
{
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let request_id = parts
            .headers
            .get("x-request-id")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string())
            .unwrap_or_else(|| {
                let seq = REQUEST_COUNTER.fetch_add(1, Ordering::Relaxed);
                format!("flow-{:016x}", seq)
            });

        Ok(RequestId(request_id))
    }
}
