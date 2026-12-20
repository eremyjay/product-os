//! WebSocket upgrade bridge for HTTP/3 extended CONNECT.

use hyper::{header::HeaderValue, Request, Response, StatusCode};
use std::prelude::v1::*;
use std::{
    boxed::Box,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex},
};
use tokio::{io::DuplexStream, task::AbortHandle};
use tokio_tungstenite::{tungstenite::protocol::Role, WebSocketStream};

/// A WebSocket over an HTTP/3 extended CONNECT stream.
pub type Http3WebSocket = WebSocketStream<DuplexStream>;

#[derive(Clone)]
pub(crate) struct Upgrade {
    state: Arc<Mutex<State>>,
}

struct State {
    io: Option<DuplexStream>,
    pending: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
    offered: Option<HeaderValue>,
    context: Option<(
        product_os_log_trace::LogTrace,
        crate::response_body_observation::HttpContext,
    )>,
    observation: Option<crate::upgrade_observation::UpgradeObservation>,
}

impl Upgrade {
    pub(crate) fn attach<B>(request: &mut Request<B>, io: DuplexStream) -> Result<Self, ()> {
        let versions = request.headers().get_all("sec-websocket-version");
        if versions.iter().count() != 1
            || versions.iter().next().map(HeaderValue::as_bytes) != Some(b"13")
        {
            return Err(());
        }
        let upgrade = Self {
            state: Arc::new(Mutex::new(State {
                io: Some(io),
                pending: None,
                offered: request.headers().get("sec-websocket-protocol").cloned(),
                context: None,
                observation: None,
            })),
        };
        request.extensions_mut().insert(upgrade.clone());
        Ok(upgrade)
    }

    pub(crate) fn matches_response<B>(&self, response: &Response<B>) -> bool {
        let pending = self
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending
            .is_some();
        pending
            && response.status() == StatusCode::OK
            && response
                .extensions()
                .get::<Self>()
                .is_some_and(|marker| Arc::ptr_eq(&self.state, &marker.state))
    }

    pub(crate) fn observe(
        &self,
        trace: product_os_log_trace::LogTrace,
        context: crate::response_body_observation::HttpContext,
    ) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.context = Some((trace, context));
    }

    /// Called only after the successful CONNECT response has been sent.
    pub(crate) fn start(&self) -> Option<UpgradeTask> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(pending) = state.pending.take() else {
            return None;
        };
        let observation = state.observation.take();
        let task = tokio::spawn(async move {
            let mut observation = observation;
            if let Some(observation) = &mut observation {
                observation.established();
            }
            pending.await;
            if let Some(observation) = &mut observation {
                observation.returned();
            }
        });
        Some(UpgradeTask(task.abort_handle()))
    }

    pub(crate) fn reject(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.pending.take().is_some() {
            if let Some(mut observation) = state.observation.take() {
                observation.failed();
            }
        }
        state.io.take();
    }

    pub(crate) fn begin<F, Fut>(&self, protocols: &[&str], callback: F) -> Response<()>
    where
        F: FnOnce(Http3WebSocket) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(io) = state.io.take() else {
            return Response::builder()
                .status(StatusCode::BAD_REQUEST)
                .body(())
                .unwrap();
        };
        let selected = state
            .offered
            .as_ref()
            .and_then(|header| header.to_str().ok())
            .and_then(|offered| {
                protocols
                    .iter()
                    .find(|candidate| offered.split(',').any(|item| item.trim() == **candidate))
            })
            .map(|value| (*value).to_owned());
        state.pending = Some(Box::pin(async move {
            let mut config = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default();
            config.max_message_size = Some(16 * 1024 * 1024);
            config.max_frame_size = Some(16 * 1024 * 1024);
            let socket = WebSocketStream::from_raw_socket(io, Role::Server, Some(config)).await;
            callback(socket).await;
        }));
        if let Some((trace, context)) = state.context.take() {
            let mut observation =
                crate::upgrade_observation::UpgradeObservation::new(trace, context, "http3");
            observation.handshake_pending();
            state.observation = Some(observation);
        }
        let mut response = Response::new(());
        response.extensions_mut().insert(self.clone());
        if let Some(selected) = selected {
            if let Ok(value) = HeaderValue::from_str(&selected) {
                response
                    .headers_mut()
                    .insert("sec-websocket-protocol", value);
            }
        }
        response
    }
}

pub(crate) struct UpgradeTask(AbortHandle);

impl Drop for UpgradeTask {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Extract an HTTP/3 WebSocket upgrade in an Axum-compatible handler.
///
/// Existing HTTP/1 and HTTP/2 WebSocket extractors remain available for TCP.
/// The application should validate its Origin and authorization policy before upgrading.
pub struct Http3WebSocketUpgrade {
    upgrade: Upgrade,
    protocols: std::vec::Vec<std::string::String>,
}

impl Http3WebSocketUpgrade {
    /// Select the first server-preferred subprotocol offered by the client.
    pub fn protocols(
        mut self,
        protocols: impl IntoIterator<Item = impl Into<std::string::String>>,
    ) -> Self {
        self.protocols = protocols.into_iter().map(Into::into).collect();
        self
    }

    /// Start the WebSocket handler and return the extended CONNECT response.
    pub fn on_upgrade<F, Fut>(self, callback: F) -> Response<product_os_router::backend::Body>
    where
        F: FnOnce(Http3WebSocket) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let protocols: std::vec::Vec<&str> = self.protocols.iter().map(|s| s.as_str()).collect();
        self.upgrade
            .begin(&protocols, callback)
            .map(|_| product_os_router::backend::Body::empty())
    }
}

#[cfg(all(feature = "framework_flow", not(feature = "flow_axum_compat")))]
impl<S: Send + Sync> product_os_router::backend::FromRequestParts<S> for Http3WebSocketUpgrade {
    type Rejection = StatusCode;

    async fn from_request_parts(
        parts: &mut hyper::http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        let upgrade = parts
            .extensions
            .remove::<Upgrade>()
            .ok_or(StatusCode::BAD_REQUEST)?;
        Ok(Self {
            upgrade,
            protocols: Vec::new(),
        })
    }
}

#[cfg(any(feature = "framework_axum", feature = "flow_axum_compat"))]
impl<S: Send + Sync> axum::extract::FromRequestParts<S> for Http3WebSocketUpgrade {
    type Rejection = StatusCode;

    async fn from_request_parts(
        parts: &mut hyper::http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        let upgrade = parts
            .extensions
            .remove::<Upgrade>()
            .ok_or(StatusCode::BAD_REQUEST)?;
        Ok(Self {
            upgrade,
            protocols: std::vec::Vec::new(),
        })
    }
}
