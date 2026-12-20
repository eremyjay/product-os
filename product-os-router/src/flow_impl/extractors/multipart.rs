//! Streaming multipart upload handler
//!
//! When `flow_axum_compat` is enabled, wraps Axum's `Multipart` extractor.
//! Otherwise, uses `multer` directly to parse multipart form data.

use std::prelude::v1::*;

#[cfg(not(feature = "flow_axum_compat"))]
use super::super::core::body::{Body, Response};
#[cfg(not(feature = "flow_axum_compat"))]
use super::super::core::{FromRequest, IntoResponse};
#[cfg(not(feature = "flow_axum_compat"))]
use product_os_http::StatusCode;

#[cfg(feature = "flow_axum_compat")]
use axum::body::Body;
#[cfg(feature = "flow_axum_compat")]
use axum::extract::{FromRequest, Multipart as AxumMultipart};
#[cfg(feature = "flow_axum_compat")]
use axum::http::Request;
#[cfg(feature = "flow_axum_compat")]
use axum::response::{IntoResponse, Response};

/// Streaming multipart extractor
#[cfg(feature = "flow_axum_compat")]
pub struct StreamingMultipart(pub AxumMultipart);

#[cfg(not(feature = "flow_axum_compat"))]
pub struct StreamingMultipart(multer::Multipart<'static>);

#[cfg(not(feature = "flow_axum_compat"))]
impl StreamingMultipart {
    /// Read the next field without buffering the complete upload.
    pub async fn next_field(&mut self) -> Option<Result<multer::Field<'static>, multer::Error>> {
        self.0.next_field().await.transpose()
    }
}

#[cfg(feature = "flow_axum_compat")]
impl StreamingMultipart {
    pub async fn next_field(
        &mut self,
    ) -> Option<Result<axum::extract::multipart::Field<'_>, axum::extract::multipart::MultipartError>>
    {
        match self.0.next_field().await {
            Ok(Some(field)) => Some(Ok(field)),
            Ok(None) => None,
            Err(e) => Some(Err(e)),
        }
    }
}

/// Rejection type for multipart extraction failures.
pub struct MultipartRejection(pub String);

impl IntoResponse for MultipartRejection {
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

#[cfg(feature = "flow_axum_compat")]
impl<S> FromRequest<S> for StreamingMultipart
where
    S: Send + Sync,
{
    type Rejection = MultipartRejection;

    async fn from_request(req: Request<Body>, state: &S) -> Result<Self, Self::Rejection> {
        match AxumMultipart::from_request(req, state).await {
            Ok(mp) => Ok(StreamingMultipart(mp)),
            Err(e) => Err(MultipartRejection(e.to_string())),
        }
    }
}

#[cfg(not(feature = "flow_axum_compat"))]
impl<S> FromRequest<S> for StreamingMultipart
where
    S: Send + Sync,
{
    type Rejection = MultipartRejection;

    async fn from_request(
        req: product_os_http::Request<Body>,
        _state: &S,
    ) -> Result<Self, Self::Rejection> {
        use product_os_http_body::BodyExt;
        let content_type = req
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| MultipartRejection("Missing multipart content type".into()))?;
        let boundary = multer::parse_boundary(content_type)
            .map_err(|error| MultipartRejection(error.to_string()))?;
        // Match the existing Flow extractors' default request body limit.
        let constraints = multer::Constraints::new()
            .size_limit(multer::SizeLimit::new().whole_stream(2 * 1024 * 1024));
        Ok(Self(multer::Multipart::with_constraints(
            req.into_body().into_data_stream(),
            boundary,
            constraints,
        )))
    }
}
