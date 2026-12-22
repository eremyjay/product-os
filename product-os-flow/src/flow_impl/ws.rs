//! Flow-native WebSocket implementation.
//!
//! Provides `WebSocket` and `Message` types that work with the Flow framework
//! without depending on Axum. WebSocket upgrade interception is handled at
//! the server level; these types are what handlers receive after the upgrade.

use std::prelude::v1::*;
use std::sync::Arc;

pub use tokio_tungstenite::tungstenite::Message;

/// A native WebSocket upgrade supplied by the server transport.
///
/// The server uses this adapter for TCP and HTTP/3 dispatch through middleware.
#[derive(Clone)]
pub struct Http3Upgrade {
    accept: Arc<
        dyn Fn(
                super::router::WsHandlerCallback,
                Vec<String>,
            ) -> product_os_http::Response<super::core::body::Body>
            + Send
            + Sync,
    >,
}

impl Http3Upgrade {
    /// Create an adapter for transports without subprotocol selection.
    pub fn new<F>(accept: F) -> Self
    where
        F: Fn(
                super::router::WsHandlerCallback,
            ) -> product_os_http::Response<super::core::body::Body>
            + Send
            + Sync
            + 'static,
    {
        Self::with_protocols(move |handler, _| accept(handler))
    }

    /// Create an adapter that receives the selected subprotocol.
    pub fn with_protocols<F>(accept: F) -> Self
    where
        F: Fn(
                super::router::WsHandlerCallback,
                Vec<String>,
            ) -> product_os_http::Response<super::core::body::Body>
            + Send
            + Sync
            + 'static,
    {
        Self {
            accept: Arc::new(accept),
        }
    }

    pub(crate) fn accept(
        &self,
        handler: super::router::WsHandlerCallback,
    ) -> product_os_http::Response<super::core::body::Body> {
        (self.accept)(handler, Vec::new())
    }
}

/// Extract a WebSocket upgrade from a valid transport handshake.
pub struct WebSocketUpgrade {
    upgrade: Http3Upgrade,
    offered: Vec<String>,
    selected: Option<String>,
}

impl WebSocketUpgrade {
    /// Select the first server-preferred protocol offered by the client.
    pub fn protocols(mut self, protocols: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.selected = protocols
            .into_iter()
            .map(Into::into)
            .find(|protocol| self.offered.iter().any(|offered| offered == protocol));
        self
    }

    /// Return the selected subprotocol, if any.
    pub fn selected_protocol(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    /// Accept the upgrade and run the callback after the handshake completes.
    pub fn on_upgrade<F, Fut>(
        self,
        callback: F,
    ) -> product_os_http::Response<super::core::body::Body>
    where
        F: FnOnce(WebSocket) -> Fut + Send + 'static,
        Fut: core::future::Future<Output = ()> + Send + 'static,
    {
        let callback = crate::_real_std::sync::Mutex::new(Some(callback));
        let handler: super::router::WsHandlerCallback = Arc::new(move |socket| {
            let callback = callback.lock().unwrap_or_else(|e| e.into_inner()).take();
            Box::pin(async move {
                if let Some(callback) = callback {
                    callback(socket).await;
                }
            })
        });
        (self.upgrade.accept)(handler, self.selected.into_iter().collect())
    }
}

impl<S: Send + Sync> super::core::FromRequestParts<S> for WebSocketUpgrade {
    type Rejection = product_os_http::StatusCode;
    async fn from_request_parts(
        parts: &mut product_os_http::request::Parts,
        _: &S,
    ) -> Result<Self, Self::Rejection> {
        let upgrade = parts
            .extensions
            .remove::<Http3Upgrade>()
            .ok_or(product_os_http::StatusCode::UPGRADE_REQUIRED)?;
        let offered = parts
            .headers
            .get_all("sec-websocket-protocol")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .map(|value| value.trim().into())
            .collect();
        Ok(Self {
            upgrade,
            offered,
            selected: None,
        })
    }
}

/// The stream type produced by awaiting `HyperWebsocket`.
///
/// `HyperWebsocketStream` = `WebSocketStream<TokioIo<Upgraded>>`.
type WsStream = hyper_tungstenite::HyperWebsocketStream;

enum Transport {
    Hyper(WsStream),
    Http3(tokio_tungstenite::WebSocketStream<tokio::io::DuplexStream>),
}

/// A WebSocket connection.
///
/// Wraps the underlying `WebSocketStream` and provides `send`/`recv`
/// convenience methods.
pub struct WebSocket {
    inner: Transport,
}

impl WebSocket {
    pub fn new(stream: WsStream) -> Self {
        Self {
            inner: Transport::Hyper(stream),
        }
    }

    /// Construct a WebSocket over an HTTP/3 extended CONNECT stream.
    pub fn from_http3(stream: tokio_tungstenite::WebSocketStream<tokio::io::DuplexStream>) -> Self {
        Self {
            inner: Transport::Http3(stream),
        }
    }

    /// Receive the next message from the peer.
    ///
    /// Returns `None` when the connection is closed.
    pub async fn recv(&mut self) -> Option<Result<Message, tokio_tungstenite::tungstenite::Error>> {
        use futures_core::Stream;
        use std::pin::Pin;

        let message = match &mut self.inner {
            Transport::Hyper(stream) => {
                std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)).await
            }
            Transport::Http3(stream) => {
                std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_next(cx)).await
            }
        };
        // Tungstenite queues automatic pong and close replies while reading.
        // Flush them before returning, even if the handler then drops the socket.
        if matches!(&message, Some(Ok(Message::Ping(_) | Message::Close(_)))) {
            use futures_sink::Sink;
            let flushed = match &mut self.inner {
                Transport::Hyper(stream) => {
                    std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_flush(cx)).await
                }
                Transport::Http3(stream) => {
                    std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_flush(cx)).await
                }
            };
            match flushed {
                Ok(()) | Err(tokio_tungstenite::tungstenite::Error::ConnectionClosed) => {}
                Err(error) => return Some(Err(error)),
            }
        }
        message
    }

    /// Send a message to the peer.
    pub async fn send(
        &mut self,
        msg: Message,
    ) -> Result<(), tokio_tungstenite::tungstenite::Error> {
        use futures_sink::Sink;
        use std::pin::Pin;

        match &mut self.inner {
            Transport::Hyper(stream) => {
                std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_ready(cx)).await?;
                Pin::new(&mut *stream).start_send(msg)?;
                std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_flush(cx)).await
            }
            Transport::Http3(stream) => {
                std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_ready(cx)).await?;
                Pin::new(&mut *stream).start_send(msg)?;
                std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_flush(cx)).await
            }
        }
    }

    /// Close the WebSocket connection gracefully.
    pub async fn close(mut self) -> Result<(), tokio_tungstenite::tungstenite::Error> {
        use futures_sink::Sink;
        use std::pin::Pin;

        match &mut self.inner {
            Transport::Hyper(stream) => {
                std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_close(cx)).await
            }
            Transport::Http3(stream) => {
                std::future::poll_fn(|cx| Pin::new(&mut *stream).poll_close(cx)).await
            }
        }
    }
}

impl futures_core::Stream for WebSocket {
    type Item = Result<Message, tokio_tungstenite::tungstenite::Error>;
    fn poll_next(
        self: core::pin::Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Option<Self::Item>> {
        use core::pin::Pin;
        match &mut self.get_mut().inner {
            Transport::Hyper(stream) => Pin::new(stream).poll_next(cx),
            Transport::Http3(stream) => Pin::new(stream).poll_next(cx),
        }
    }
}

impl futures_sink::Sink<Message> for WebSocket {
    type Error = tokio_tungstenite::tungstenite::Error;
    fn poll_ready(
        self: core::pin::Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Result<(), Self::Error>> {
        use core::pin::Pin;
        match &mut self.get_mut().inner {
            Transport::Hyper(stream) => Pin::new(stream).poll_ready(cx),
            Transport::Http3(stream) => Pin::new(stream).poll_ready(cx),
        }
    }
    fn start_send(self: core::pin::Pin<&mut Self>, message: Message) -> Result<(), Self::Error> {
        use core::pin::Pin;
        match &mut self.get_mut().inner {
            Transport::Hyper(stream) => Pin::new(stream).start_send(message),
            Transport::Http3(stream) => Pin::new(stream).start_send(message),
        }
    }
    fn poll_flush(
        self: core::pin::Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Result<(), Self::Error>> {
        use core::pin::Pin;
        match &mut self.get_mut().inner {
            Transport::Hyper(stream) => Pin::new(stream).poll_flush(cx),
            Transport::Http3(stream) => Pin::new(stream).poll_flush(cx),
        }
    }
    fn poll_close(
        self: core::pin::Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
    ) -> core::task::Poll<Result<(), Self::Error>> {
        use core::pin::Pin;
        match &mut self.get_mut().inner {
            Transport::Hyper(stream) => Pin::new(stream).poll_close(cx),
            Transport::Http3(stream) => Pin::new(stream).poll_close(cx),
        }
    }
}
