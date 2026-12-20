//! Concrete implementation of HTTP body types.
//!
//! This module provides [`BodyBytes`], a flexible HTTP body type that can represent
//! various kinds of bodies (empty, full, streaming, etc.) with a unified interface.

// Adapted from hudsucker

use crate::error::BodyError as Error;
use alloc::borrow::ToOwned;
use alloc::string::{String, ToString};
use bytes::Bytes;
use http_body::{Body, Frame, SizeHint};
use http_body_util::{BodyExt, Collected, Empty, Full};

#[cfg(feature = "stream")]
use alloc::boxed::Box;
#[cfg(any(feature = "stream", feature = "box_body"))]
use futures::Stream;
#[cfg(feature = "stream")]
use http_body_util::BodyStream;
#[cfg(any(feature = "stream", feature = "box_body"))]
use http_body_util::StreamBody;

use product_os_http::{Request, Response};

#[cfg(feature = "stream")]
use crate::data_stream::{DataStream, DataStreamBody};
#[cfg(any(feature = "incoming", feature = "stream"))]
use hyper::body::Incoming;

#[cfg(feature = "box_body")]
use futures::TryStreamExt;
#[cfg(feature = "box_body")]
use futures_util::TryStream;
#[cfg(feature = "box_body")]
use http_body_util::combinators::BoxBody;

#[cfg(feature = "std")]
use std::{pin::Pin, task::Poll};

#[derive(Debug)]
enum Internal {
    Collected(Collected<Bytes>),
    Empty(Empty<Bytes>),
    Full(Full<Bytes>),
    String(String),
    #[cfg(feature = "stream")]
    BodyStream(BodyStream<Incoming>),
    #[cfg(feature = "stream")]
    Stream(StreamBody<DataStream<DataStreamBody>>),
    #[cfg(feature = "box_body")]
    BoxBody(BoxBody<Bytes, Error>),
    #[cfg(feature = "incoming")]
    Incoming(Incoming),
}

/// A concrete implementation of an HTTP body.
///
/// `BodyBytes` is an enum-backed type that can represent various kinds of HTTP bodies:
/// - Empty bodies
/// - Full bodies with all data available upfront
/// - Streaming bodies from various sources
/// - Collected bodies
/// - Boxed bodies for type erasure
///
/// # Examples
///
/// ## Creating an empty body
///
/// ```rust
/// use product_os_http_body::BodyBytes;
///
/// let body = BodyBytes::empty();
/// ```
///
/// ## Creating a body from bytes
///
/// ```rust
/// use product_os_http_body::{BodyBytes, Bytes};
///
/// let body = BodyBytes::new(Bytes::from("Hello, World!"));
/// ```
///
/// ## Creating a body from a string
///
/// ```rust
/// use product_os_http_body::BodyBytes;
///
/// let body = BodyBytes::from("string data");
/// let body2 = BodyBytes::from(String::from("owned string"));
/// ```
///
/// # Feature-gated functionality
///
/// Some constructors and conversions are only available with specific features:
///
/// - `stream`: Enables `new_stream()` and `from_stream()` for streaming bodies
/// - `box_body`: Enables conversions from `BoxBody`
/// - `incoming`: Enables conversions from `hyper::body::Incoming`
///
/// # Body trait implementation
///
/// `BodyBytes` implements the `http_body::Body` trait (when the `std` feature is enabled),
/// allowing it to be used anywhere an HTTP body is expected.
#[derive(Debug)]
pub struct BodyBytes {
    inner: Internal,
}

impl Default for BodyBytes {
    fn default() -> Self {
        Self::empty()
    }
}

impl BodyBytes {
    /// Wrap a sendable HTTP body without buffering it or discarding trailers.
    ///
    /// The wrapper serializes access to bodies that are not `Sync`. The body
    /// remains owned by one consumer and is never replayed.
    #[cfg(feature = "box_body")]
    pub fn from_send_body<B>(body: B) -> Self
    where
        B: Body<Data = Bytes> + Send + 'static,
        B::Error: core::fmt::Display,
    {
        Self::from_body(SynchronizedBody(std::sync::Mutex::new(
            std::boxed::Box::pin(body),
        )))
    }

    /// Wrap a streaming HTTP body without buffering its frames.
    #[cfg(feature = "box_body")]
    pub fn from_body<B>(body: B) -> Self
    where
        B: Body<Data = Bytes> + Send + Sync + 'static,
        B::Error: core::fmt::Display,
    {
        Self {
            inner: Internal::BoxBody(
                body.map_err(|error| Error::Network(error.to_string()))
                    .boxed(),
            ),
        }
    }

    /// Clone a body when its remaining data is known to be replayable.
    /// Streaming and opaque collected bodies return `None` without being read.
    pub fn try_clone(&self) -> Option<Self> {
        match &self.inner {
            Internal::Empty(_) => Some(Self::empty()),
            Internal::Full(body) => Some(Self {
                inner: Internal::Full(body.clone()),
            }),
            Internal::String(body) => Some(Self {
                inner: Internal::String(body.clone()),
            }),
            _ => None,
        }
    }

    pub fn empty() -> Self {
        Self::from(Empty::new())
    }

    pub fn new(bytes: Bytes) -> Self {
        Self {
            inner: Internal::Full(Full::new(bytes)),
        }
    }

    #[cfg(feature = "stream")]
    pub fn new_stream<
        E: Into<Box<dyn core::error::Error + core::marker::Send + Sync + 'static>>,
    >(
        s: impl Stream<Item = Result<Bytes, E>> + Send + 'static,
    ) -> Self {
        let stream_body = DataStreamBody::stream(s);
        let data_stream = DataStream(stream_body);

        Self {
            inner: Internal::Stream(StreamBody::new(data_stream)),
        }
    }

    pub async fn convert_to_bytes(self) -> Result<Bytes, Error> {
        match self.inner {
            Internal::String(s) => Ok(Bytes::from(s.to_owned())),
            Internal::Empty(e) => {
                let bytes = e
                    .collect()
                    .await
                    .map_err(|e| Error::Network(e.to_string()))?
                    .to_bytes();
                Ok(bytes)
            }
            Internal::Full(f) => {
                let bytes = f
                    .collect()
                    .await
                    .map_err(|e| Error::Network(e.to_string()))?
                    .to_bytes();
                Ok(bytes)
            }
            Internal::Collected(c) => {
                let bytes = c
                    .collect()
                    .await
                    .map_err(|e| Error::Network(e.to_string()))?
                    .to_bytes();
                Ok(bytes)
            }
            #[cfg(feature = "stream")]
            Internal::BodyStream(b) => {
                let bytes = BodyExt::collect(b)
                    .await
                    .map_err(|e| Error::Network(e.to_string()))?
                    .to_bytes();
                Ok(bytes)
            }
            #[cfg(feature = "stream")]
            Internal::Stream(b) => {
                let bytes = BodyExt::collect(b)
                    .await
                    .map_err(|e| Error::Network(e.to_string()))?
                    .to_bytes();
                Ok(bytes)
            }
            #[cfg(feature = "box_body")]
            Internal::BoxBody(b) => {
                let bytes = b
                    .collect()
                    .await
                    .map_err(|e| Error::Network(e.to_string()))?
                    .to_bytes();
                Ok(bytes)
            }
            #[cfg(feature = "incoming")]
            Internal::Incoming(i) => {
                let bytes = i
                    .collect()
                    .await
                    .map_err(|e| Error::Network(e.to_string()))?
                    .to_bytes();
                Ok(bytes)
            }
        }
    }

    pub async fn as_bytes(&mut self) -> Result<Bytes, Error> {
        match &mut self.inner {
            Internal::String(s) => Ok(Bytes::from(s.to_owned())),
            Internal::Empty(e) => {
                let bytes = e
                    .collect()
                    .await
                    .map_err(|e| Error::Network(e.to_string()))?
                    .to_bytes();
                self.inner = Internal::Empty(Empty::new());
                Ok(bytes)
            }
            Internal::Full(f) => {
                let bytes = f
                    .collect()
                    .await
                    .map_err(|e| Error::Network(e.to_string()))?
                    .to_bytes();
                self.inner = Internal::Full(Full::new(bytes.to_owned()));
                Ok(bytes)
            }
            Internal::Collected(c) => {
                let bytes = c
                    .collect()
                    .await
                    .map_err(|e| Error::Network(e.to_string()))?
                    .to_bytes();
                self.inner = Internal::Collected(
                    Full::new(bytes.to_owned())
                        .collect()
                        .await
                        .map_err(|e| Error::Network(e.to_string()))?,
                );
                Ok(bytes)
            }
            #[cfg(feature = "stream")]
            Internal::BodyStream(b) => {
                let bytes = BodyExt::collect(b)
                    .await
                    .map_err(|e| Error::Network(e.to_string()))?
                    .to_bytes();
                self.inner = Internal::Collected(
                    Full::new(bytes.to_owned())
                        .collect()
                        .await
                        .map_err(|e| Error::Network(e.to_string()))?,
                );
                Ok(bytes)
            }
            #[cfg(feature = "stream")]
            Internal::Stream(b) => {
                let bytes = BodyExt::collect(b)
                    .await
                    .map_err(|e| Error::Network(e.to_string()))?
                    .to_bytes();
                self.inner = Internal::Collected(
                    Full::new(bytes.to_owned())
                        .collect()
                        .await
                        .map_err(|e| Error::Network(e.to_string()))?,
                );
                Ok(bytes)
            }
            #[cfg(feature = "box_body")]
            Internal::BoxBody(_b) => {
                /*
                let bytes = b.collect().await.unwrap().to_bytes();
                self.inner = Internal::BoxBody(BoxBody::new(Full::new(bytes.to_owned())));
                bytes
                */
                Err(Error::DecodeToBytes(String::from(
                    "Box body not yet implemented",
                )))
            }
            #[cfg(feature = "incoming")]
            Internal::Incoming(_i) => Err(Error::DecodeToBytes(String::from(
                "Incoming not yet implemented",
            ))),
        }
    }

    #[cfg(feature = "box_body")]
    pub fn from_stream<S>(stream: S) -> Self
    where
        S: TryStream + Send + Sync + 'static,
        S::Ok: Into<Bytes>,
        S::Error: Into<Error>,
    {
        Self {
            inner: Internal::BoxBody(BoxBody::new(StreamBody::new(
                stream
                    .map_ok(Into::into)
                    .map_ok(Frame::data)
                    .map_err(Into::into),
            ))),
        }
    }
}

#[cfg(feature = "box_body")]
struct SynchronizedBody<B>(std::sync::Mutex<Pin<std::boxed::Box<B>>>);

#[cfg(feature = "box_body")]
impl<B: Body<Data = Bytes>> Body for SynchronizedBody<B> {
    type Data = Bytes;
    type Error = B::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut core::task::Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        self.get_mut()
            .0
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
            .poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .size_hint()
    }
}

impl Body for BodyBytes {
    type Data = Bytes;
    type Error = Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        match &mut self.inner {
            Internal::Collected(body) => Pin::new(body).poll_frame(cx).map_err(|e| match e {}),
            Internal::Empty(body) => Pin::new(body).poll_frame(cx).map_err(|e| match e {}),
            Internal::Full(body) => Pin::new(body).poll_frame(cx).map_err(|e| match e {}),
            Internal::String(body) => Pin::new(body).poll_frame(cx).map_err(|e| match e {}),
            #[cfg(feature = "stream")]
            Internal::BodyStream(body) => match Pin::new(body).poll_frame(cx) {
                Poll::Ready(Some(ready)) => match ready {
                    Ok(frame) => Poll::Ready(Some(Ok(frame))),
                    Err(e) => Poll::Ready(Some(Err(Error::Network(e.to_string())))),
                },
                Poll::Ready(None) => Poll::Ready(None),
                Poll::Pending => Poll::Pending,
            },
            #[cfg(feature = "stream")]
            Internal::Stream(body) => match Pin::new(body).poll_frame(cx) {
                Poll::Ready(Some(ready)) => match ready {
                    Ok(frame) => Poll::Ready(Some(Ok(frame))),
                    Err(e) => Poll::Ready(Some(Err(e))),
                },
                Poll::Ready(None) => Poll::Ready(None),
                Poll::Pending => Poll::Pending,
            },
            #[cfg(feature = "box_body")]
            Internal::BoxBody(body) => Pin::new(body).poll_frame(cx),
            #[cfg(feature = "incoming")]
            Internal::Incoming(body) => Pin::new(body)
                .poll_frame(cx)
                .map_err(|e| Error::Network(e.to_string())),
        }
    }

    fn is_end_stream(&self) -> bool {
        match &self.inner {
            Internal::Collected(body) => body.is_end_stream(),
            Internal::Empty(body) => body.is_end_stream(),
            Internal::Full(body) => body.is_end_stream(),
            Internal::String(body) => body.is_end_stream(),
            #[cfg(feature = "stream")]
            Internal::BodyStream(body) => body.is_end_stream(),
            #[cfg(feature = "stream")]
            Internal::Stream(body) => body.is_end_stream(),
            #[cfg(feature = "box_body")]
            Internal::BoxBody(body) => body.is_end_stream(),
            #[cfg(feature = "incoming")]
            Internal::Incoming(body) => body.is_end_stream(),
        }
    }

    fn size_hint(&self) -> SizeHint {
        match &self.inner {
            Internal::Collected(body) => body.size_hint(),
            Internal::Empty(body) => body.size_hint(),
            Internal::Full(body) => body.size_hint(),
            Internal::String(body) => body.size_hint(),
            #[cfg(feature = "stream")]
            Internal::BodyStream(body) => Body::size_hint(body),
            #[cfg(feature = "stream")]
            Internal::Stream(body) => Body::size_hint(body),
            #[cfg(feature = "box_body")]
            Internal::BoxBody(body) => body.size_hint(),
            #[cfg(feature = "incoming")]
            Internal::Incoming(body) => body.size_hint(),
        }
    }
}

impl From<Collected<Bytes>> for BodyBytes {
    fn from(value: Collected<Bytes>) -> Self {
        Self {
            inner: Internal::Collected(value),
        }
    }
}

impl From<Empty<Bytes>> for BodyBytes {
    fn from(value: Empty<Bytes>) -> Self {
        Self {
            inner: Internal::Empty(value),
        }
    }
}

impl From<Full<Bytes>> for BodyBytes {
    fn from(value: Full<Bytes>) -> Self {
        Self {
            inner: Internal::Full(value),
        }
    }
}

#[cfg(all(test, feature = "stream"))]
mod tests {
    use super::*;
    use alloc::vec;

    #[tokio::test]
    async fn failed_stream_collection_returns_error_without_panicking() {
        let body = BodyBytes::new_stream(futures::stream::iter(vec![Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "stream cancelled",
        ))]));
        let result = body.convert_to_bytes().await;
        assert!(matches!(result, Err(Error::Network(_))));
    }
}

#[cfg(feature = "stream")]
impl From<BodyStream<Incoming>> for BodyBytes {
    fn from(value: BodyStream<Incoming>) -> Self {
        Self {
            inner: Internal::BodyStream(value),
        }
    }
}

#[cfg(feature = "stream")]
impl From<DataStreamBody> for BodyBytes {
    fn from(value: DataStreamBody) -> Self {
        let data_stream = DataStream(value);

        Self {
            inner: Internal::Stream(StreamBody::new(data_stream)),
        }
    }
}

#[cfg(feature = "box_body")]
impl From<BoxBody<Bytes, Error>> for BodyBytes {
    fn from(value: BoxBody<Bytes, Error>) -> Self {
        Self {
            inner: Internal::BoxBody(value),
        }
    }
}

#[cfg(feature = "incoming")]
impl From<Incoming> for BodyBytes {
    fn from(value: Incoming) -> Self {
        Self {
            inner: Internal::Incoming(value),
        }
    }
}

impl From<Bytes> for BodyBytes {
    fn from(value: Bytes) -> Self {
        Self {
            inner: Internal::Full(Full::new(value)),
        }
    }
}

impl From<alloc::vec::Vec<u8>> for BodyBytes {
    fn from(value: alloc::vec::Vec<u8>) -> Self {
        Self {
            inner: Internal::Full(Full::new(Bytes::from(value))),
        }
    }
}

impl From<String> for BodyBytes {
    fn from(value: String) -> Self {
        Self {
            inner: Internal::String(value),
        }
    }
}

impl From<&'static str> for BodyBytes {
    fn from(value: &'static str) -> Self {
        Self {
            inner: Internal::Full(Full::new(Bytes::from_static(value.as_bytes()))),
        }
    }
}

impl From<&'static [u8]> for BodyBytes {
    fn from(value: &'static [u8]) -> Self {
        Self {
            inner: Internal::Full(Full::new(Bytes::from_static(value))),
        }
    }
}

impl<T> From<Request<T>> for BodyBytes
where
    T: Into<BodyBytes>,
{
    fn from(value: Request<T>) -> Self {
        value.into_body().into()
    }
}

impl<T> From<Response<T>> for BodyBytes
where
    T: Into<BodyBytes>,
{
    fn from(value: Response<T>) -> Self {
        value.into_body().into()
    }
}

#[cfg(feature = "box_body")]
impl<S> From<StreamBody<S>> for BodyBytes
where
    S: Stream<Item = Result<Frame<Bytes>, Error>> + Send + Sync + 'static,
{
    fn from(value: StreamBody<S>) -> Self {
        Self {
            inner: Internal::BoxBody(BoxBody::new(value)),
        }
    }
}

#[cfg(feature = "axum")]
impl axum_core::response::IntoResponse for BodyBytes {
    fn into_response(self) -> axum_core::response::Response {
        axum_core::response::Response::new(axum_core::body::Body::new(self))
    }
}
