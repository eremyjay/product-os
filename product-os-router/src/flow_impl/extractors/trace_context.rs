//! W3C Trace Context header extraction for distributed tracing
//!
//! Parses the `traceparent` and optional `tracestate` headers as defined in
//! <https://www.w3.org/TR/trace-context/>.

use std::prelude::v1::*;

#[cfg(not(feature = "flow_axum_compat"))]
use super::super::core::body::{Body, Response};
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
use axum::response::{IntoResponse, Response};

/// Parsed W3C `traceparent` header.
///
/// Format: `{version}-{trace_id}-{parent_id}-{trace_flags}`
#[derive(Debug, Clone)]
pub struct TraceContext {
    pub version: u8,
    pub trace_id: String,
    pub parent_id: String,
    pub trace_flags: u8,
    pub trace_state: Option<String>,
}

/// Rejection when the `traceparent` header is missing or malformed.
#[derive(Debug)]
pub struct TraceContextRejection(pub &'static str);

impl IntoResponse for TraceContextRejection {
    fn into_response(self) -> Response {
        #[cfg(not(feature = "flow_axum_compat"))]
        {
            product_os_http::Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .header("content-type", "text/plain; charset=utf-8")
                .body(Body::from(self.0))
                .unwrap()
        }
        #[cfg(feature = "flow_axum_compat")]
        {
            (axum::http::StatusCode::BAD_REQUEST, self.0).into_response()
        }
    }
}

impl<S> FromRequestParts<S> for TraceContext
where
    S: Send + Sync,
{
    type Rejection = TraceContextRejection;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let header = parts
            .headers
            .get("traceparent")
            .and_then(|v| v.to_str().ok())
            .ok_or(TraceContextRejection("Missing traceparent header"))?;

        let mut segments = header.split('-');
        let (Some(version), Some(trace_id), Some(parent_id), Some(flags), None) = (
            segments.next(),
            segments.next(),
            segments.next(),
            segments.next(),
            segments.next(),
        ) else {
            return Err(TraceContextRejection("Invalid traceparent format"));
        };

        let version = u8::from_str_radix(version, 16)
            .map_err(|_| TraceContextRejection("Invalid version"))?;
        let trace_flags = u8::from_str_radix(flags, 16)
            .map_err(|_| TraceContextRejection("Invalid trace flags"))?;

        if trace_id.len() != 32 || parent_id.len() != 16 {
            return Err(TraceContextRejection("Invalid trace/parent ID length"));
        }

        let trace_state = parts
            .headers
            .get("tracestate")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string());

        Ok(TraceContext {
            version,
            trace_id: trace_id.to_string(),
            parent_id: parent_id.to_string(),
            trace_flags,
            trace_state,
        })
    }
}
