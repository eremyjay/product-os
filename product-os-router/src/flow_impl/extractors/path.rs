//! Zero-copy path parameter extractor
//!
//! Provides efficient path parameter extraction with minimal allocations

use std::ops::{Deref, DerefMut};
use std::prelude::v1::*;

use serde::de::DeserializeOwned;

use super::super::router::PathParams;
use product_os_http::request::Parts;

#[cfg(not(feature = "flow_axum_compat"))]
use super::super::core::body::Response;
#[cfg(not(feature = "flow_axum_compat"))]
use super::super::core::{FromRequestParts, IntoResponse};
#[cfg(not(feature = "flow_axum_compat"))]
use product_os_http::StatusCode;

#[cfg(feature = "flow_axum_compat")]
use axum::extract::FromRequestParts;

/// Zero-copy path parameter extractor
///
/// This extractor provides efficient path parameter extraction by working
/// directly with the request's extensions where parameters are stored by
/// the router, avoiding unnecessary allocations.
#[derive(Debug, Clone, Copy, Default)]
pub struct Path<T>(pub T);

impl<T> Deref for Path<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<T> DerefMut for Path<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

// --- Flow-native implementation ---

#[cfg(not(feature = "flow_axum_compat"))]
#[derive(Debug)]
pub enum FlowPathRejection {
    Missing,
    Deserialize(String),
}

#[cfg(not(feature = "flow_axum_compat"))]
impl IntoResponse for FlowPathRejection {
    fn into_response(self) -> Response {
        let msg = match &self {
            Self::Missing => "No path parameters found".to_string(),
            Self::Deserialize(e) => format!("Invalid path parameters: {}", e),
        };
        product_os_http::Response::builder()
            .status(StatusCode::BAD_REQUEST)
            .header("content-type", "text/plain; charset=utf-8")
            .body(super::super::core::body::Body::from(msg))
            .unwrap()
    }
}

fn deserialize_params<T: DeserializeOwned>(params: &PathParams) -> Result<T, String> {
    let decoded_params = params
        .0
        .iter()
        .map(|(key, value)| {
            crate::route_path::percent_decode(value).map(|value| (key.clone(), value))
        })
        .collect::<Result<Vec<_>, String>>()?;
    let encoded = decoded_params
        .iter()
        .map(|(key, value)| format!("{}={}", percent_encode(key), percent_encode(value)))
        .collect::<Vec<_>>()
        .join("&");

    serde_urlencoded::from_str::<T>(&encoded)
        .or_else(|map_err| {
            // serde_urlencoded always produces map-like data. For scalar types
            // like String, u32, etc. (single path param), wrap the value in a
            // JSON string and let serde_json parse it.
            if decoded_params.len() == 1 {
                let raw = &decoded_params[0].1;
                // Try as a JSON string first (for String, &str types)
                let json_str = format!("\"{}\"", raw.replace('\\', "\\\\").replace('"', "\\\""));
                serde_json::from_str::<T>(&json_str)
                    .or_else(|_| {
                        // Try as a bare JSON value (for numeric types like u32, i64)
                        serde_json::from_str::<T>(raw)
                    })
                    .map_err(|_| map_err.to_string())
            } else {
                Err(map_err.to_string())
            }
        })
        .map_err(|e| e.to_string())
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push('%');
                out.push(char::from(HEX[(b >> 4) as usize]));
                out.push(char::from(HEX[(b & 0x0f) as usize]));
            }
        }
    }
    out
}

const HEX: [u8; 16] = *b"0123456789ABCDEF";

#[cfg(not(feature = "flow_axum_compat"))]
impl<T, S> FromRequestParts<S> for Path<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = FlowPathRejection;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let params = parts
            .extensions
            .get::<PathParams>()
            .ok_or(FlowPathRejection::Missing)?;

        let value = deserialize_params(params).map_err(FlowPathRejection::Deserialize)?;

        Ok(Path(value))
    }
}

// --- Axum compat implementation ---
// Still uses Flow's PathParams from extensions (not Axum's internal UrlParams)
// because Flow's router is what populates extensions.

#[cfg(feature = "flow_axum_compat")]
#[derive(Debug)]
pub struct FlowPathRejection(pub String);

#[cfg(feature = "flow_axum_compat")]
impl axum::response::IntoResponse for FlowPathRejection {
    fn into_response(self) -> axum::response::Response {
        (axum::http::StatusCode::BAD_REQUEST, self.0).into_response()
    }
}

#[cfg(feature = "flow_axum_compat")]
impl<T, S> FromRequestParts<S> for Path<T>
where
    T: DeserializeOwned + Send,
    S: Send + Sync,
{
    type Rejection = FlowPathRejection;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let params = parts
            .extensions
            .get::<PathParams>()
            .ok_or_else(|| FlowPathRejection("No path parameters found".to_string()))?;

        let value = deserialize_params(params).map_err(FlowPathRejection)?;

        Ok(Path(value))
    }
}
