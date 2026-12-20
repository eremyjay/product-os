//! Flow-native body type
//!
//! Provides a `Body` type alias and `Response` type alias that are independent
//! of other web frameworks.

use std::prelude::v1::*;

pub type Body = product_os_http_body::BodyBytes;

pub type Response = product_os_http::Response<Body>;

/// Collect a body into `Bytes`, rejecting payloads larger than `limit`.
///
/// Uses `Limited` to enforce the size cap incrementally during streaming,
/// preventing a large body from being fully buffered before rejection.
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
