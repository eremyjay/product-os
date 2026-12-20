//! Zero-copy query parameter extractor
//!
//! Provides efficient query string parameter extraction

use std::ops::{Deref, DerefMut};
use std::prelude::v1::*;

use serde::de::DeserializeOwned;

use super::super::core::body::Response;
use super::super::core::{FromRequestParts, IntoResponse};
use product_os_http::request::Parts;
use product_os_http::StatusCode;

/// Zero-copy query parameter extractor
#[derive(Debug, Clone, Copy, Default)]
pub struct Query<T>(pub T);

impl<T> Deref for Query<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for Query<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

// --- Flow-native implementation ---

#[derive(Debug)]
pub struct FlowQueryRejection(pub String);

impl IntoResponse for FlowQueryRejection {
    fn into_response(self) -> Response {
        product_os_http::Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .header("content-type", "text/plain; charset=utf-8")
            .body(super::super::core::body::Body::from(format!(
                "Invalid query string: {}",
                self.0
            )))
            .unwrap()
    }
}

impl<T, S> FromRequestParts<S> for Query<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = FlowQueryRejection;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let query = parts.uri.query().unwrap_or("");
        let value =
            serde_urlencoded::from_str(query).map_err(|e| FlowQueryRejection(e.to_string()))?;
        Ok(Query(value))
    }
}

// --- Axum compat implementation ---
