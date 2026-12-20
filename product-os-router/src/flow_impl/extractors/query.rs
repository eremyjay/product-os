//! Zero-copy query parameter extractor
//!
//! Provides efficient query string parameter extraction

use std::ops::{Deref, DerefMut};
use std::prelude::v1::*;

use serde::de::DeserializeOwned;

#[cfg(not(feature = "flow_axum_compat"))]
use super::super::core::body::Response;
#[cfg(not(feature = "flow_axum_compat"))]
use super::super::core::{FromRequestParts, IntoResponse};
#[cfg(not(feature = "flow_axum_compat"))]
use product_os_http::request::Parts;
#[cfg(not(feature = "flow_axum_compat"))]
use product_os_http::StatusCode;

#[cfg(feature = "flow_axum_compat")]
use axum::extract::{rejection::QueryRejection, FromRequestParts};
#[cfg(feature = "flow_axum_compat")]
use axum::http::request::Parts;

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

#[cfg(not(feature = "flow_axum_compat"))]
#[derive(Debug)]
pub struct FlowQueryRejection(pub String);

#[cfg(not(feature = "flow_axum_compat"))]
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

#[cfg(not(feature = "flow_axum_compat"))]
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

#[cfg(feature = "flow_axum_compat")]
impl<T, S> FromRequestParts<S> for Query<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = QueryRejection;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        match axum::extract::Query::<T>::from_request_parts(parts, state).await {
            Ok(axum::extract::Query(value)) => Ok(Query(value)),
            Err(rejection) => Err(rejection),
        }
    }
}
