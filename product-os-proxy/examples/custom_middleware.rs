//! Custom middleware example
//!
//! This example shows how to implement custom middleware to inspect
//! and modify HTTP requests and responses.
//!
//! To run: cargo run --example custom_middleware --features="default"

use async_trait::async_trait;
use product_os_http::{Request, Response};
use product_os_http_body::BodyBytes as Body;
use product_os_proxy::{
    NetworkProxy, NetworkProxyCertificateAuthority, NetworkProxyCertificateAuthorityManaged,
    NetworkProxyCompression, NetworkProxyNetwork,
};
use product_os_proxy::{Proxy, ProxyMiddleware};
use product_os_request::ProductOSResponse;
use product_os_server::{BeforeResult, ProductOSMiddleware, ProductOSMiddlewareAsync, RequestData};
use std::sync::Arc;

/// Custom middleware that logs all requests and responses
#[derive(Clone)]
struct LoggingMiddleware {
    prefix: String,
}

impl LoggingMiddleware {
    fn new(prefix: impl Into<String>) -> Self {
        Self {
            prefix: prefix.into(),
        }
    }
}

impl ProductOSMiddleware for LoggingMiddleware {}

#[async_trait]
impl ProductOSMiddlewareAsync for LoggingMiddleware {
    async fn before(&self, request: Request<Body>) -> BeforeResult {
        tracing::info!(
            "{} Request: {} {} from {:?}",
            self.prefix,
            request.method(),
            request.uri(),
            request.headers().get("user-agent")
        );

        // You could modify the request here
        // For example, add custom headers:
        // let (mut parts, body) = request.into_parts();
        // parts.headers.insert("X-Custom-Header", HeaderValue::from_static("value"));
        // let request = Request::from_parts(parts, body);

        BeforeResult::Result(request)
    }

    async fn after(&self, response: Response<Body>, request_data: RequestData) -> Response<Body> {
        tracing::info!(
            "{} Response: {} for {:?} {}",
            self.prefix,
            response.status(),
            request_data.method,
            request_data.uri
        );

        // You could modify the response here
        // For example, add custom headers or modify the body

        response
    }

    async fn success(
        &self,
        response: Response<Body>,
        _request_data: RequestData,
    ) -> Response<Body> {
        // Called for 2xx responses
        response
    }

    async fn failure(
        &self,
        response: Response<Body>,
        _request_data: RequestData,
    ) -> Response<Body> {
        // Called for non-2xx responses
        tracing::warn!(
            "{} Request failed with status: {}",
            self.prefix,
            response.status()
        );
        response
    }

    async fn error(&self) -> Response<Body> {
        tracing::error!("{} Internal error occurred", self.prefix);
        Response::builder()
            .status(500)
            .body(Body::empty())
            .unwrap_or_else(|_| Response::new(Body::empty()))
    }

    async fn before_product_os_response(&self, request: Request<Body>) -> BeforeResult {
        BeforeResult::Result(request)
    }

    async fn after_product_os_response(
        &self,
        response: ProductOSResponse<Body>,
        _request_data: RequestData,
    ) -> Response<Body> {
        let status = response
            .try_status()
            .unwrap_or(product_os_http::StatusCode::INTERNAL_SERVER_ERROR);
        let headers = response.try_get_headers().unwrap_or_default();

        let mut builder = Response::builder().status(status);
        for (key, value) in headers {
            builder = builder.header(key, value);
        }

        let (_, mut body) = match response.try_parts() {
            Some(parts) => parts,
            None => {
                return Response::builder()
                    .status(500)
                    .body(Body::empty())
                    .unwrap_or_else(|_| Response::new(Body::empty()));
            }
        };
        match body.as_bytes().await {
            Ok(bytes) => builder
                .body(Body::new(product_os_http_body::Bytes::from(bytes.to_vec())))
                .unwrap_or_else(|_| Response::new(Body::empty())),
            Err(_) => Response::builder()
                .status(500)
                .body(Body::empty())
                .unwrap_or_else(|_| Response::new(Body::empty())),
        }
    }
}

#[tokio::main]
async fn main() -> Result<(), product_os_utilities::ProductOSError> {
    // Initialize tracing
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .try_init()
        .ok();

    tracing::info!("Starting custom middleware proxy example");

    // Configure the proxy
    let config = NetworkProxy {
        enable: true,
        network: NetworkProxyNetwork {
            secure: true,
            host: "127.0.0.1".to_string(),
            port: 8888,
            listen_all_interfaces: false,
            allow_insecure: false,
            insecure_port: 8889,
        },
        certificate_authority: Some(NetworkProxyCertificateAuthority {
            managed: Some(NetworkProxyCertificateAuthorityManaged {
                enabled: true,
                serve_cert_endpoint: true,
                ..Default::default()
            }),
            ..Default::default()
        }),
        compression: NetworkProxyCompression::None,
        custom_requester: false,
        enable_tunnel: false,
        ..Default::default()
    };

    // Create proxy with custom middleware
    let mut proxy = Proxy::new(config);
    let managed = Proxy::load_or_create_managed_certificate_authority(None)?;
    tracing::info!(
        "Managed CA path: {}",
        managed.cert_path.unwrap_or_default().display()
    );

    // Create and set custom middleware
    let logging_middleware = LoggingMiddleware::new("[PROXY]");
    let middleware = ProxyMiddleware::new(Arc::new(logging_middleware));
    proxy.set_middleware(Some(middleware));

    tracing::info!(
        "Proxy with custom middleware starting on http://127.0.0.1:{}",
        proxy.get_port()
    );
    tracing::info!("All requests and responses will be logged");
    tracing::info!("Press Ctrl+C to stop");

    // Start the proxy
    proxy.run().await?;

    // Keep alive
    tokio::signal::ctrl_c()
        .await
        .map_err(|e| product_os_utilities::ProductOSError::GenericError(e.to_string()))?;

    tracing::info!("Shutting down...");
    proxy.halt().await?;
    Ok(())
}
