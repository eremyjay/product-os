//! Streaming multipart upload handler
//!
//! Uses `multer` to parse multipart form data.

use std::prelude::v1::*;

use super::super::core::body::{Body, Response};
use super::super::core::{FromRequest, IntoResponse};
use product_os_http::StatusCode;

/// Streaming multipart extractor

pub struct StreamingMultipart(multer::Multipart<'static>);

impl StreamingMultipart {
    /// Read the next field without buffering the complete upload.
    pub async fn next_field(&mut self) -> Option<Result<multer::Field<'static>, multer::Error>> {
        self.0.next_field().await.transpose()
    }
}

/// Rejection type for multipart extraction failures.
pub struct MultipartRejection(pub String);

impl IntoResponse for MultipartRejection {
    fn into_response(self) -> Response {
        {
            product_os_http::Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .header("content-type", "text/plain; charset=utf-8")
                .body(Body::from(self.0))
                .unwrap()
        }
    }
}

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
