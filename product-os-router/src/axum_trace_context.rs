//! W3C Trace Context extractor for the `framework-axum` feature.
//!
//! Standalone version that implements `axum::extract::FromRequestParts`.

use std::prelude::v1::*;

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};

/// Parsed W3C `traceparent` header.
#[derive(Debug, Clone)]
pub struct TraceContext {
    pub version: u8,
    pub trace_id: String,
    pub parent_id: String,
    pub trace_flags: u8,
    pub trace_state: Option<String>,
}

#[derive(Debug)]
pub struct TraceContextRejection(pub &'static str);

impl IntoResponse for TraceContextRejection {
    fn into_response(self) -> Response {
        (axum::http::StatusCode::BAD_REQUEST, self.0).into_response()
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

        let segments: Vec<&str> = header.split('-').collect();
        if segments.len() != 4 {
            return Err(TraceContextRejection("Invalid traceparent format"));
        }

        let version = u8::from_str_radix(segments[0], 16)
            .map_err(|_| TraceContextRejection("Invalid version"))?;
        let trace_id = segments[1].to_string();
        let parent_id = segments[2].to_string();
        let trace_flags = u8::from_str_radix(segments[3], 16)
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
            trace_id,
            parent_id,
            trace_flags,
            trace_state,
        })
    }
}
