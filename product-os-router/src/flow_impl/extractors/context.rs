//! Context extractors for request metadata
//!
//! Provides `RequestId` (unique per-request identifier) and `ClientAddr`
//! (client socket address) extractors.

use std::prelude::v1::*;
use std::sync::atomic::{AtomicU64, Ordering};

#[cfg(not(feature = "flow_axum_compat"))]
use super::super::core::FromRequestParts;
#[cfg(not(feature = "flow_axum_compat"))]
use product_os_http::request::Parts;
#[cfg(not(feature = "flow_axum_compat"))]
use product_os_http::StatusCode;

#[cfg(feature = "flow_axum_compat")]
use axum::extract::FromRequestParts;
#[cfg(feature = "flow_axum_compat")]
use axum::http::request::Parts;

#[cfg(feature = "std")]
extern crate std as real_std;
#[cfg(feature = "std")]
use real_std::net::SocketAddr;

static REQUEST_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Flow-native `ConnectInfo` for injecting connection metadata.
#[derive(Clone, Debug)]
pub struct ConnectInfo<T>(pub T);

/// Request ID extractor
///
/// Extracts a unique request ID from the `x-request-id` header, or generates
/// one using a monotonic counter combined with thread identity.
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

/// Client address extractor
///
/// Extracts the client's socket address from the connection info.
/// Uses the Flow-native `ConnectInfo<SocketAddr>` from request extensions.
#[cfg(feature = "std")]
pub struct ClientAddr(pub SocketAddr);

#[cfg(all(feature = "std", not(feature = "flow_axum_compat")))]
impl<S> FromRequestParts<S> for ClientAddr
where
    S: Send + Sync,
{
    type Rejection = (StatusCode, &'static str);

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ci| ClientAddr(ci.0))
            .ok_or((
                StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to get client address",
            ))
    }
}

#[cfg(all(feature = "std", feature = "flow_axum_compat"))]
impl<S> FromRequestParts<S> for ClientAddr
where
    S: Send + Sync,
{
    type Rejection = (axum::http::StatusCode, &'static str);

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match axum::extract::ConnectInfo::<SocketAddr>::from_request_parts(parts, state).await {
            Ok(axum::extract::ConnectInfo(addr)) => Ok(ClientAddr(addr)),
            Err(_) => Err((
                axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to get client address",
            )),
        }
    }
}
