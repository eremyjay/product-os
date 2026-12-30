//! Request validation middleware
//!
//! Validates incoming requests for:
//! - Content-Type matching
//! - Body size limits
//! - Required headers

use std::convert::Infallible;
use std::future::Future;
use std::pin::Pin;
use std::prelude::v1::*;
use std::task::{Context, Poll};

#[cfg(feature = "tower-compat")]
use tower::{Layer, Service};

use super::super::core::body::{Body, Response};
use super::super::core::IntoResponse;
use crate::{Request, StatusCode};

/// Validation rules for incoming requests.
#[derive(Clone)]
pub struct ValidationConfig {
    pub allowed_content_types: Vec<String>,
    pub max_body_size: usize,
    pub required_headers: Vec<String>,
}

impl Default for ValidationConfig {
    fn default() -> Self {
        Self {
            allowed_content_types: Vec::new(),
            max_body_size: 0,
            required_headers: Vec::new(),
        }
    }
}

/// Tower `Layer` for request validation.
#[derive(Clone)]
pub struct ValidationLayer {
    config: ValidationConfig,
}

impl ValidationLayer {
    pub fn new(config: ValidationConfig) -> Self {
        Self { config }
    }
}

#[cfg(feature = "tower-compat")]
impl<S> Layer<S> for ValidationLayer {
    type Service = ValidationService<S>;

    fn layer(&self, inner: S) -> Self::Service {
        ValidationService {
            inner,
            config: self.config.clone(),
        }
    }
}

#[cfg(feature = "pathway")]
impl<S> product_os_pathway::ServiceWrapper<S> for ValidationLayer {
    type Service = ValidationService<S>;

    fn wrap(&self, inner: S) -> Self::Service {
        ValidationService {
            inner,
            config: self.config.clone(),
        }
    }
}

/// Tower `Service` wrapper implementing request validation.
#[derive(Clone)]
pub struct ValidationService<S> {
    inner: S,
    config: ValidationConfig,
}

impl<S> ValidationService<S> {
    fn validate_request(&self, req: &Request<Body>) -> Result<(), Response> {
        if !self.config.allowed_content_types.is_empty() {
            let ct = req
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("");

            if !self
                .config
                .allowed_content_types
                .iter()
                .any(|allowed| ct.starts_with(allowed.as_str()))
            {
                return Err((
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    "Unsupported Content-Type",
                )
                    .into_response());
            }
        }

        if self.config.max_body_size > 0 {
            let content_length = req
                .headers()
                .get("content-length")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<usize>().ok());

            match content_length {
                Some(cl) if cl > self.config.max_body_size => {
                    return Err(
                        (StatusCode::PAYLOAD_TOO_LARGE, "Payload too large").into_response()
                    );
                }
                None => {
                    // No Content-Length (e.g. chunked encoding). The body
                    // size cannot be validated up-front so we reject the
                    // request when there is no Content-Length and enforcement
                    // is required. Callers relying on chunked uploads should
                    // set max_body_size to 0 to skip the check.
                    let is_chunked = req
                        .headers()
                        .get("transfer-encoding")
                        .and_then(|v| v.to_str().ok())
                        .map_or(false, |te| te.to_ascii_lowercase().contains("chunked"));
                    if is_chunked {
                        return Err((StatusCode::LENGTH_REQUIRED, "Content-Length required")
                            .into_response());
                    }
                }
                _ => {}
            }
        }

        for header in &self.config.required_headers {
            if !req.headers().contains_key(header.as_str()) {
                let msg = format!("Missing required header: {}", header);
                return Err((StatusCode::BAD_REQUEST, msg).into_response());
            }
        }

        Ok(())
    }
}

#[pin_project::pin_project(project = ValidationFutureProj)]
pub enum ValidationFuture<F> {
    Inner {
        #[pin]
        future: F,
    },
    Rejected {
        response: Option<Response>,
    },
}
impl<F: Future<Output = Result<Response, Infallible>>> Future for ValidationFuture<F> {
    type Output = Result<Response, Infallible>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match self.project() {
            ValidationFutureProj::Inner { future } => future.poll(cx),
            ValidationFutureProj::Rejected { response } => {
                Poll::Ready(Ok(response.take().expect("future polled after completion")))
            }
        }
    }
}
#[cfg(feature = "tower-compat")]
impl<S> Service<Request<Body>> for ValidationService<S>
where
    S: Service<Request<Body>, Response = Response, Error = Infallible>,
{
    type Response = Response;
    type Error = Infallible;
    type Future = ValidationFuture<S::Future>;
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }
    fn call(&mut self, req: Request<Body>) -> Self::Future {
        match self.validate_request(&req) {
            Err(response) => ValidationFuture::Rejected {
                response: Some(response),
            },
            Ok(()) => ValidationFuture::Inner {
                future: self.inner.call(req),
            },
        }
    }
}

#[cfg(feature = "pathway")]
impl<S> product_os_pathway::Service<Request<Body>> for ValidationService<S>
where
    S: product_os_pathway::Service<Request<Body>, Response = Response, Error = Infallible>,
{
    type Response = Response;
    type Error = Infallible;
    type Future<'a>
        = ValidationFuture<S::Future<'a>>
    where
        Self: 'a,
        Request<Body>: 'a;

    fn execute<'a>(
        &'a self,
        request: Request<Body>,
        context: &'a product_os_pathway::RequestContext,
    ) -> Self::Future<'a>
    where
        Request<Body>: 'a,
    {
        match self.validate_request(&request) {
            Err(response) => ValidationFuture::Rejected {
                response: Some(response),
            },
            Ok(()) => ValidationFuture::Inner {
                future: self.inner.execute(request, context),
            },
        }
    }
}
