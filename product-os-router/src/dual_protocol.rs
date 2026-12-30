//! HTTP to HTTPS upgrade layer
//!
//! This module provides middleware for automatically redirecting HTTP requests to HTTPS.

use std::prelude::v1::*;

use std::fmt::Debug;
#[cfg(feature = "tower-compat")]
use std::fmt::{self, Formatter};
use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll};

use pin_project::pin_project;
use product_os_http::header::{HOST, LOCATION, UPGRADE};
use product_os_http::uri::{Authority, Scheme};
use product_os_http::{HeaderValue, Request, Response, StatusCode, Uri};
use product_os_http_body::Bytes;
use product_os_http_body::{Either, Empty};
#[cfg(feature = "tower-compat")]
use tower_layer::Layer;
#[cfg(feature = "tower-compat")]
use tower_service_crate::Service as TowerService;

/// Protocol indicator for HTTP/HTTPS connections
///
/// Used to identify whether a connection is encrypted (TLS) or plain (HTTP).
#[cfg(feature = "framework-axum")]
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Protocol {
    /// This connection is encrypted with TLS.
    Tls,
    /// This connection is unencrypted.
    Plain,
}

#[cfg(feature = "framework-flow")]
pub use product_os_flow::Protocol;

/// Layer for upgrading HTTP connections to HTTPS
///
/// Automatically redirects HTTP requests to HTTPS using a 301 redirect.
/// WebSocket connections (`ws://`) are redirected to `wss://`.
///
/// # Examples
///
/// ```rust
/// use product_os_router::UpgradeHttpLayer;
/// use tower::Layer;
///
/// let layer = UpgradeHttpLayer;
/// // Apply to your service
/// ```
#[derive(Clone, Copy, Debug)]
pub struct UpgradeHttpLayer;

#[cfg(feature = "tower-compat")]
impl<Service> Layer<Service> for UpgradeHttpLayer {
    type Service = UpgradeHttp<Service>;

    fn layer(&self, inner: Service) -> Self::Service {
        UpgradeHttp::new(inner)
    }
}

#[cfg(feature = "pathway")]
impl<S> product_os_pathway::ServiceWrapper<S> for UpgradeHttpLayer {
    type Service = UpgradeHttp<S>;
    fn wrap(&self, inner: S) -> Self::Service {
        UpgradeHttp::new(inner)
    }
}

/// [`Service`](TowerService) upgrading HTTP requests to HTTPS by using a
/// [301 "Moved Permanently"](https://tools.ietf.org/html/rfc7231#section-6.4.2)
/// status code.
///
/// Note that this [`Service`](TowerService) always redirects with the given
/// path and query. Depending on how you apply this [`Service`](TowerService) it
/// will redirect even in the case of a resulting 404 "Not Found" status code at
/// the destination.
#[derive(Clone, Debug)]
pub struct UpgradeHttp<Service> {
    /// Wrapped user-provided [`Service`](TowerService).
    service: Service,
}

impl<Service> UpgradeHttp<Service> {
    /// Creates a new [`UpgradeHttp`].
    pub const fn new(service: Service) -> Self {
        Self { service }
    }

    /// Consumes the [`UpgradeHttp`], returning the wrapped
    /// [`Service`](TowerService).
    pub fn into_inner(self) -> Service {
        self.service
    }

    /// Return a reference to the wrapped [`Service`](TowerService).
    pub const fn get_ref(&self) -> &Service {
        &self.service
    }

    /// Return a mutable reference to the wrapped [`Service`](TowerService).
    pub fn get_mut(&mut self) -> &mut Service {
        &mut self.service
    }
}

#[cfg(feature = "tower-compat")]
impl<Service, RequestBody, ResponseBody> TowerService<Request<RequestBody>> for UpgradeHttp<Service>
where
    Service: TowerService<Request<RequestBody>, Response = Response<ResponseBody>>,
{
    type Response = Response<Either<ResponseBody, Empty<Bytes>>>;
    type Error = Service::Error;
    type Future = UpgradeHttpFuture<Service, Request<RequestBody>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.service.poll_ready(cx)
    }

    fn call(&mut self, req: Request<RequestBody>) -> Self::Future {
        match redirect_response(&req) {
            Some(response) => UpgradeHttpFuture::new_upgrade(response),
            None => UpgradeHttpFuture::new_service(self.service.call(req)),
        }
    }
}

/// [`Future`](TowerService::Future) type for [`UpgradeHttp`].
#[cfg(feature = "tower-compat")]
#[pin_project]
pub struct UpgradeHttpFuture<Service, Request>(#[pin] FutureServe<Service, Request>)
where
    Service: TowerService<Request>;

/// Holds [`Future`] to serve for [`UpgradeHttpFuture`].
#[cfg(feature = "tower-compat")]
#[derive(Debug)]
#[pin_project(project = UpgradeHttpFutureProj)]
enum FutureServe<Service, Request>
where
    Service: TowerService<Request>,
{
    /// The request was using the HTTPS protocol, so we
    /// will pass-through the wrapped [`Service`](TowerService).
    Service(#[pin] Service::Future),
    /// The request was using the HTTP protocol, so we
    /// will upgrade the connection.
    Upgrade(Option<Response<Empty<Bytes>>>),
}

// Rust can't figure out the correct bounds.
#[cfg(feature = "tower-compat")]
impl<Service, Request> Debug for UpgradeHttpFuture<Service, Request>
where
    Service: TowerService<Request>,
    FutureServe<Service, Request>: Debug,
{
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("UpgradeHttpFuture")
            .field(&self.0)
            .finish()
    }
}

#[cfg(feature = "tower-compat")]
impl<Service, Request> UpgradeHttpFuture<Service, Request>
where
    Service: TowerService<Request>,
{
    /// Create a [`UpgradeHttpFuture`] in the [`Service`](FutureServe::Service)
    /// state.
    const fn new_service(future: Service::Future) -> Self {
        Self(FutureServe::Service(future))
    }

    /// Create a [`UpgradeHttpFuture`] in the [`Upgrade`](FutureServe::Upgrade)
    /// state.
    const fn new_upgrade(response: Response<Empty<Bytes>>) -> Self {
        Self(FutureServe::Upgrade(Some(response)))
    }
}

#[cfg(feature = "tower-compat")]
impl<Service, Request, ResponseBody> Future for UpgradeHttpFuture<Service, Request>
where
    Service: TowerService<Request, Response = Response<ResponseBody>>,
{
    type Output = Result<Response<Either<ResponseBody, Empty<Bytes>>>, Service::Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match self.project().0.project() {
            UpgradeHttpFutureProj::Service(future) => {
                future.poll(cx).map_ok(|result| result.map(Either::Left))
            }
            UpgradeHttpFutureProj::Upgrade(response) => Poll::Ready(Ok(response
                .take()
                .expect("polled again after `Poll::Ready`")
                .map(Either::Right))),
        }
    }
}

/// Native future for protocol redirects and TLS pass-through.
#[cfg(feature = "pathway")]
#[pin_project(project = PathwayUpgradeFutureProj)]
pub enum PathwayUpgradeFuture<F> {
    /// Inner service response for a TLS request.
    Service {
        #[pin]
        future: F,
    },
    /// Redirect or protocol error returned without calling the inner service.
    Upgrade {
        response: Option<Response<Empty<Bytes>>>,
    },
}

#[cfg(feature = "pathway")]
impl<F, B, E> Future for PathwayUpgradeFuture<F>
where
    F: Future<Output = Result<Response<B>, E>>,
{
    type Output = Result<Response<Either<B, Empty<Bytes>>>, E>;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        match self.project() {
            PathwayUpgradeFutureProj::Service { future } => future
                .poll(cx)
                .map_ok(|response| response.map(Either::Left)),
            PathwayUpgradeFutureProj::Upgrade { response } => Poll::Ready(Ok(response
                .take()
                .expect("polled again after completion")
                .map(Either::Right))),
        }
    }
}

#[cfg(feature = "pathway")]
impl<S, RequestBody, ResponseBody> product_os_pathway::Service<Request<RequestBody>>
    for UpgradeHttp<S>
where
    S: product_os_pathway::Service<Request<RequestBody>, Response = Response<ResponseBody>>,
{
    type Response = Response<Either<ResponseBody, Empty<Bytes>>>;
    type Error = S::Error;
    type Future<'a>
        = PathwayUpgradeFuture<S::Future<'a>>
    where
        Self: 'a,
        Request<RequestBody>: 'a;

    fn execute<'a>(
        &'a self,
        request: Request<RequestBody>,
        context: &'a product_os_pathway::RequestContext,
    ) -> Self::Future<'a>
    where
        Request<RequestBody>: 'a,
    {
        match redirect_response(&request) {
            Some(response) => PathwayUpgradeFuture::Upgrade {
                response: Some(response),
            },
            None => PathwayUpgradeFuture::Service {
                future: self.service.execute(request, context),
            },
        }
    }
}

/// Construct a redirect or protocol error, or return `None` for TLS pass-through.
fn redirect_response<B>(req: &Request<B>) -> Option<Response<Empty<Bytes>>> {
    match req.extensions().get::<Protocol>().copied() {
        None => Some(
            Response::builder()
                .status(StatusCode::INTERNAL_SERVER_ERROR)
                .body(Empty::new())
                .expect("building empty 500 response"),
        ),
        Some(Protocol::Tls) => None,
        Some(Protocol::Plain) => {
            let response = Response::builder();
            let response = if let Some((authority, scheme)) =
                extract_authority(req).and_then(|authority| {
                    let uri = req.uri();
                    if uri.scheme_str() == Some("ws")
                        || req.headers().get(UPGRADE)
                            == Some(&HeaderValue::from_static("websocket"))
                    {
                        Some((
                            authority,
                            Scheme::try_from("wss").expect("ASCII string is valid"),
                        ))
                    } else if uri.scheme() == Some(&Scheme::HTTP) || uri.scheme_str().is_none() {
                        Some((authority, Scheme::HTTPS))
                    } else {
                        None
                    }
                }) {
                let mut uri = Uri::builder().scheme(scheme).authority(authority);
                if let Some(path_and_query) = req.uri().path_and_query() {
                    uri = uri.path_and_query(path_and_query.clone());
                }
                response.status(StatusCode::MOVED_PERMANENTLY).header(
                    LOCATION,
                    uri.build().expect("invalid path and query").to_string(),
                )
            } else {
                response.status(StatusCode::BAD_REQUEST)
            };
            Some(response.body(Empty::new()).expect("invalid header or body"))
        }
    }
}

/// Extracts the host from a request, converting it to an [`Authority`].
fn extract_authority<Body>(request: &Request<Body>) -> Option<Authority> {
    /// `X-Forwarded-Host` header string.
    const X_FORWARDED_HOST: &str = "x-forwarded-host";

    let headers = request.headers();

    headers
        .get(X_FORWARDED_HOST)
        .or_else(|| headers.get(HOST))
        .and_then(|header| header.to_str().ok())
        .or_else(|| request.uri().host())
        .and_then(|host| Authority::try_from(host).ok())
}
