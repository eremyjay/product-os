//! Optional HTTP middleware contracts used by Product OS integrations.

use async_trait::async_trait;
use product_os_http::{HeaderMap, Request, Response, Uri};
use product_os_http_body::BodyBytes as Body;
use product_os_request::{Method, ProductOSResponse};

/// Result returned by a middleware's `before` hook.
///
/// `Result` forwards the (possibly modified) request to the inner service.
/// `Bypass` short-circuits the chain and returns a response immediately.
pub enum BeforeResult {
    Result(Request<Body>),
    Bypass(Response<Body>),
}

/// Result returned by a BoxBody middleware's `before` hook.
pub enum BeforeResultBoxBody {
    Result(Request<Body>),
    Bypass(Response<Body>),
}

/// Snapshot of request metadata captured before calling the inner service.
#[derive(Debug, Clone)]
pub struct RequestData {
    pub method: Method,
    pub headers: HeaderMap,
    pub uri: Uri,
}

impl RequestData {
    pub fn new() -> Self {
        Self {
            method: Method::GET,
            headers: Default::default(),
            uri: Default::default(),
        }
    }
}

impl Default for RequestData {
    fn default() -> Self {
        Self::new()
    }
}

/// Marker super-trait for Product OS middleware contracts.
pub trait ProductOSMiddleware: Send + Sync {}

/// Async request and response middleware contract.
#[async_trait]
pub trait ProductOSMiddlewareAsync: ProductOSMiddleware {
    async fn before(&self, request: Request<Body>) -> BeforeResult;
    async fn after(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    async fn success(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    async fn failure(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    async fn error(&self) -> Response<Body>;

    async fn before_product_os_response(&self, request: Request<Body>) -> BeforeResult;
    async fn after_product_os_response(
        &self,
        response: ProductOSResponse<Body>,
        request_data: RequestData,
    ) -> Response<Body>;
}

/// Synchronous request and response middleware contract.
pub trait ProductOSMiddlewareSync: ProductOSMiddleware {
    fn before(&self, request: Request<Body>) -> BeforeResult;
    fn after(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    fn success(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    fn failure(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    fn error(&self) -> Response<Body>;

    fn before_product_os_response(&self, request: Request<Body>) -> BeforeResult;
    fn after_product_os_response(
        &self,
        response: ProductOSResponse<Body>,
        request_data: RequestData,
    ) -> Response<Body>;
}

/// Async BoxBody request and response middleware contract.
#[async_trait]
pub trait ProductOSMiddlewareBoxBodyAsync: ProductOSMiddleware {
    async fn before(&self, request: Request<Body>) -> BeforeResultBoxBody;
    async fn after(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    async fn success(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    async fn failure(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    async fn error(&self) -> Response<Body>;
}

/// Synchronous BoxBody request and response middleware contract.
pub trait ProductOSMiddlewareBoxBody: ProductOSMiddleware {
    fn before(&self, request: Request<Body>) -> BeforeResultBoxBody;
    fn after(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    fn success(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    fn failure(&self, response: Response<Body>, request_data: RequestData) -> Response<Body>;
    fn error(&self) -> Response<Body>;
}
