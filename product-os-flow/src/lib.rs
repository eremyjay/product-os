//! Native Product OS Flow routing and serving.
#![allow(unused_imports)]

extern crate std as _real_std;

pub use product_os_http::{
    header::{HeaderMap, HeaderName, HeaderValue},
    request::Parts as RequestParts,
    response::Parts as ResponseParts,
    Request, Response, StatusCode, Uri,
};
pub use product_os_http_body::{BodyBytes, Bytes};
pub use product_os_request::Method;
pub use tower::{Layer, Service, ServiceBuilder, ServiceExt};

pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

#[cfg(feature = "cors")]
mod cors;
#[cfg(feature = "csrf")]
mod csrf;
#[cfg(feature = "csrf")]
pub use csrf::{CsrfConfig, CsrfError, CsrfLayer, CsrfToken, Key as CsrfKey};
#[cfg(feature = "distributed-tracing")]
mod distributed_tracing;
#[cfg(feature = "distributed-tracing")]
pub use product_os_server_core::IngressSpanOwned;
pub mod events;
pub mod flow_impl;
mod route_path;

pub use flow_impl::core::body::{Body, Response as FlowResponse};
pub use flow_impl::core::response::Redirect;
pub use flow_impl::core::{FromRequest, FromRequestParts, Handler, IntoResponse};
pub use flow_impl::extractors::context::{ClientAddr, ConnectInfo};
pub use flow_impl::extractors::form::StreamingForm as Form;
#[cfg(feature = "extract_headers")]
pub use flow_impl::extractors::headers::Headers;
pub use flow_impl::extractors::json::StreamingJson as Json;
pub use flow_impl::extractors::state::FromRef;
pub use flow_impl::extractors::{Path, Query, RequestId, State, TraceContext};
pub use flow_impl::method_router::*;
pub use flow_impl::router::NextService;
#[cfg(feature = "sse")]
pub use flow_impl::sse::{Event, KeepAlive, Sse};
#[cfg(feature = "ws")]
pub use flow_impl::ws::{Message, WebSocket, WebSocketUpgrade};
pub use flow_impl::*;

/// Extract a value from request extensions.
#[derive(Debug, Clone, Copy, Default)]
pub struct Extension<T>(pub T);

impl<T> std::ops::Deref for Extension<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> std::ops::DerefMut for Extension<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

impl<T: Clone + Send + Sync + 'static, S: Send + Sync> FromRequestParts<S> for Extension<T> {
    type Rejection = (StatusCode, &'static str);
    async fn from_request_parts(parts: &mut RequestParts, _: &S) -> Result<Self, Self::Rejection> {
        parts.extensions.get::<T>().cloned().map(Self).ok_or((
            StatusCode::INTERNAL_SERVER_ERROR,
            "Extension not found in request",
        ))
    }
}

impl<T: Clone + Send + Sync + 'static, S: Send + Sync> FromRequestParts<S>
    for Option<Extension<T>>
{
    type Rejection = std::convert::Infallible;
    async fn from_request_parts(parts: &mut RequestParts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(parts.extensions.get::<T>().cloned().map(Extension))
    }
}

/// Insert a value into every request's extensions.
pub fn extension_layer<T: Clone + Send + Sync + 'static>(
    value: T,
) -> tower::util::MapRequestLayer<impl Fn(Request<Body>) -> Request<Body> + Clone> {
    tower::util::MapRequestLayer::new(move |mut request: Request<Body>| {
        request.extensions_mut().insert(value.clone());
        request
    })
}

/// Transport protocol attached to incoming requests.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Protocol {
    Tls,
    Plain,
}

#[cfg(feature = "server")]
mod flow_http_server;
#[cfg(all(feature = "server", feature = "tls"))]
mod flow_https_server;
#[cfg(all(feature = "server", feature = "ws"))]
mod flow_websocket_upgrade;

/// Standalone HTTP and HTTPS listeners.
#[cfg(feature = "server")]
pub mod server {
    pub use crate::flow_http_server::{
        create_flow_http_service, create_flow_http_service_with_shutdown,
        serve_flow_http_with_policy, serve_flow_http_with_policy_readiness,
    };
    #[cfg(feature = "tls")]
    pub use crate::flow_https_server::{
        create_flow_https_service, create_flow_https_service_with_shutdown,
        create_flow_https_with_mode, create_flow_https_with_mode_readiness,
        serve_flow_https_on_listener,
    };
    #[cfg(feature = "tls")]
    pub use product_os_server_core::tls::create_rustls_config_with_mode;
    pub use product_os_server_core::{ConnectionId, Http3Config, ServerShutdown, TlsMode};
}
