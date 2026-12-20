//! Flow-native body type
//!
//! Provides a `Body` type alias and `Response` type alias that are independent
//! of Axum when `flow_axum_compat` is not enabled.

use std::prelude::v1::*;

#[cfg(not(feature = "flow_axum_compat"))]
pub type Body = product_os_http_body::BodyBytes;

#[cfg(feature = "flow_axum_compat")]
pub type Body = axum::body::Body;

pub type Response = product_os_http::Response<Body>;

/// Collect a body into `Bytes`, rejecting payloads larger than `limit`.
///
/// Uses `Limited` to enforce the size cap incrementally during streaming,
/// preventing a large body from being fully buffered before rejection.
#[cfg(not(feature = "flow_axum_compat"))]
pub async fn to_bytes(
    body: Body,
    limit: usize,
) -> Result<product_os_http_body::Bytes, BodyCollectError> {
    use product_os_http_body::{BodyExt, Limited};

    let limited = Limited::new(body, limit);
    let collected = limited
        .collect()
        .await
        .map_err(|_| BodyCollectError::TooLarge)?;
    Ok(collected.to_bytes())
}

#[cfg(feature = "flow_axum_compat")]
pub async fn to_bytes(
    body: Body,
    limit: usize,
) -> Result<product_os_http_body::Bytes, BodyCollectError> {
    axum::body::to_bytes(body, limit).await.map_err(|e| {
        let msg = e.to_string();
        if msg.contains("length limit") || msg.contains("too large") {
            BodyCollectError::TooLarge
        } else {
            BodyCollectError::CollectFailed
        }
    })
}

#[derive(Debug)]
pub enum BodyCollectError {
    TooLarge,
    CollectFailed,
}

impl core::fmt::Display for BodyCollectError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::TooLarge => write!(f, "body too large"),
            Self::CollectFailed => write!(f, "failed to collect body"),
        }
    }
}
