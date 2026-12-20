use core::marker::PhantomData;
use std::prelude::v1::*;

use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll},
};

use axum::body::HttpBody;
use axum::http::{Request, Response};

use tower_layer::Layer;
use tower_service::Service;

use crate::{Body, BoxError, Bytes, IntoResponse, StatusCode};

/// middleware to set wrapper layer
pub struct WrapperLayer<L, S, ResBody = Body> {
    inner_layer: L,
    service_phantom: PhantomData<S>,
    // Use fn() -> ResBody to avoid Sync/Send requirements on ResBody for the struct itself
    body_phantom: PhantomData<fn() -> ResBody>,
}

// Manually implement Clone to avoid requiring ResBody: Clone
impl<L: Clone, S, ResBody> Clone for WrapperLayer<L, S, ResBody> {
    fn clone(&self) -> Self {
        Self {
            inner_layer: self.inner_layer.clone(),
            service_phantom: PhantomData,
            body_phantom: PhantomData,
        }
    }
}

impl<L, S, ResBody> WrapperLayer<L, S, ResBody>
where
    L: Layer<S>,
    S: Service<Request<Body>> + Clone + Send + Sync + 'static,
{
    pub fn new(layer: L) -> Self {
        Self {
            inner_layer: layer,
            service_phantom: PhantomData,
            body_phantom: PhantomData,
        }
    }
}
impl<L, S, ResBody> Layer<S> for WrapperLayer<L, S, ResBody>
where
    L: Layer<S>,
    ResBody: HttpBody<Data = Bytes> + Send + 'static,
    ResBody::Error: Into<BoxError>,
{
    type Service = WrapperService<L::Service, ResBody>;

    fn layer(&self, inner_service: S) -> Self::Service {
        // Apply the inner layer (e.g., CorsLayer, TraceLayer) to the service
        let layered_service = self.inner_layer.layer(inner_service);
        WrapperService::new(layered_service)
    }
}

pub struct WrapperService<S, ResBody = Body> {
    inner_service: S,
    readiness_failed: bool,
    // Use fn() -> ResBody to avoid Sync/Send requirements on ResBody for the struct itself
    _body_marker: PhantomData<fn() -> ResBody>,
}

// Manually implement Clone to avoid requiring ResBody: Clone
impl<S: Clone, ResBody> Clone for WrapperService<S, ResBody> {
    fn clone(&self) -> Self {
        Self {
            inner_service: self.inner_service.clone(),
            readiness_failed: false,
            _body_marker: PhantomData,
        }
    }
}

impl<S, ResBody> WrapperService<S, ResBody> {
    pub fn new(inner_service: S) -> Self {
        Self {
            inner_service,
            readiness_failed: false,
            _body_marker: PhantomData,
        }
    }
}

impl<S, Req, ResBody> Service<Req> for WrapperService<S, ResBody>
where
    S: Service<Req, Response = Response<ResBody>>,
    S::Error: Into<BoxError>,
    S::Future: Send + 'static,
    ResBody: HttpBody<Data = Bytes> + Send + 'static,
    ResBody::Error: Into<BoxError>,
{
    type Response = Response<Body>;
    type Error = std::convert::Infallible;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context) -> Poll<Result<(), Self::Error>> {
        // Axum requires Error = Infallible for route services. Retain readiness
        // failures and turn them into a generic 500 on the corresponding call.
        if self.readiness_failed {
            return Poll::Ready(Ok(()));
        }
        match self.inner_service.poll_ready(cx) {
            Poll::Ready(Ok(())) => Poll::Ready(Ok(())),
            Poll::Ready(Err(_)) => {
                self.readiness_failed = true;
                Poll::Ready(Ok(()))
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn call(&mut self, req: Req) -> Self::Future {
        if core::mem::replace(&mut self.readiness_failed, false) {
            return Box::pin(async { Ok(internal_server_error()) });
        }
        let response_future = self.inner_service.call(req);
        Box::pin(async move {
            match response_future.await {
                Ok(response) => Ok(response.into_response()),
                Err(_) => Ok(internal_server_error()),
            }
        })
    }
}

fn internal_server_error() -> Response<Body> {
    product_os_request::Response::builder()
        .status(StatusCode::INTERNAL_SERVER_ERROR)
        .body(Body::from("Internal Server Error"))
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::_real_std::io;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use tower_service::Service;

    #[derive(Clone)]
    struct FailingService {
        readiness_failure: bool,
        calls: Arc<AtomicUsize>,
    }

    impl Service<Request<Body>> for FailingService {
        type Response = Response<Body>;
        type Error = io::Error;
        type Future = std::future::Ready<Result<Self::Response, Self::Error>>;

        fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
            if self.readiness_failure {
                Poll::Ready(Err(io::Error::other("private readiness diagnostic")))
            } else {
                Poll::Ready(Ok(()))
            }
        }

        fn call(&mut self, _: Request<Body>) -> Self::Future {
            self.calls.fetch_add(1, Ordering::SeqCst);
            std::future::ready(Err(io::Error::other("private service diagnostic")))
        }
    }

    async fn assert_generic_error(response: Response<Body>) {
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(body, "Internal Server Error");
        assert!(!String::from_utf8_lossy(&body).contains("private"));
    }

    #[tokio::test]
    async fn readiness_errors_are_not_followed_by_service_calls() {
        let calls = Arc::new(AtomicUsize::new(0));
        let service = WrapperService::new(FailingService {
            readiness_failure: true,
            calls: calls.clone(),
        });
        let response = tower::ServiceExt::oneshot(
            service,
            Request::builder().uri("/").body(Body::empty()).unwrap(),
        )
        .await
        .unwrap();
        assert_generic_error(response).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn service_errors_do_not_leak_diagnostics_in_responses() {
        let calls = Arc::new(AtomicUsize::new(0));
        let service = WrapperService::new(FailingService {
            readiness_failure: false,
            calls: calls.clone(),
        });
        let response = tower::ServiceExt::oneshot(
            service,
            Request::builder().uri("/").body(Body::empty()).unwrap(),
        )
        .await
        .unwrap();
        assert_generic_error(response).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
