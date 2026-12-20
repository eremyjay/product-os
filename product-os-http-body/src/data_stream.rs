#![cfg(feature = "stream")]
// Taken from reqwest

use alloc::boxed::Box;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::task::{ready, Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http_body::Body as HttpBody;
use http_body_util::combinators::BoxBody;
//use sync_wrapper::SyncWrapper;
use crate::BodyError;
use pin_project_lite::pin_project;
use tokio::fs::File;
use tokio::time::Sleep;
use tokio_util::io::ReaderStream;

/// An asynchronous request body.
pub struct DataStreamBody {
    inner: DataStreamInner,
}

#[derive(Debug)]
enum DataStreamInner {
    Reusable(Bytes),
    Streaming(BoxBody<Bytes, Box<dyn std::error::Error + Send + Sync>>),
}

pin_project! {
    /// A body with a total timeout.
    ///
    /// The timeout does not reset upon each chunk, but rather requires the whole
    /// body be streamed before the deadline is reached.
    pub(crate) struct TotalTimeoutBody<B> {
        #[pin]
        inner: B,
        timeout: Pin<Box<Sleep>>,
    }
}

pin_project! {
    pub(crate) struct ReadTimeoutBody<B> {
        #[pin]
        inner: B,
        #[pin]
        sleep: Option<Sleep>,
        timeout: Duration,
    }
}

#[derive(Debug)]
pub(crate) struct DataStream<B>(pub(crate) B);

impl DataStreamBody {
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match &self.inner {
            DataStreamInner::Reusable(bytes) => Some(bytes.as_ref()),
            DataStreamInner::Streaming(..) => None,
        }
    }

    pub fn wrap_stream<S>(stream: S) -> DataStreamBody
    where
        S: futures_core::stream::TryStream + Send + 'static,
        S::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
        Bytes: From<S::Ok>,
    {
        DataStreamBody::stream(stream)
    }

    pub(crate) fn stream<S>(stream: S) -> DataStreamBody
    where
        S: futures_core::stream::TryStream + Send + 'static,
        S::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
        Bytes: From<S::Ok>,
    {
        use futures_util::TryStreamExt;
        use http_body::Frame;
        use http_body_util::StreamBody;

        let body = http_body_util::BodyExt::boxed(StreamBody::new(sync_wrapper::SyncStream::new(
            stream
                .map_ok(|d| Frame::data(Bytes::from(d)))
                .map_err(Into::into),
        )));
        DataStreamBody {
            inner: DataStreamInner::Streaming(body),
        }
    }

    pub(crate) fn empty() -> DataStreamBody {
        DataStreamBody::reusable(Bytes::new())
    }

    pub(crate) fn reusable(chunk: Bytes) -> DataStreamBody {
        DataStreamBody {
            inner: DataStreamInner::Reusable(chunk),
        }
    }

    pub fn wrap<B>(inner: B) -> DataStreamBody
    where
        B: HttpBody + Send + Sync + 'static,
        B::Data: Into<Bytes>,
        B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
    {
        use http_body_util::BodyExt;

        let boxed = IntoBytesBody { inner }.map_err(Into::into).boxed();

        DataStreamBody {
            inner: DataStreamInner::Streaming(boxed),
        }
    }

    #[allow(dead_code)]
    pub(crate) fn try_reuse(self) -> (Option<Bytes>, Self) {
        let reuse = match self.inner {
            DataStreamInner::Reusable(ref chunk) => Some(chunk.clone()),
            DataStreamInner::Streaming { .. } => None,
        };

        (reuse, self)
    }

    #[allow(dead_code)]
    pub(crate) fn try_clone(&self) -> Option<DataStreamBody> {
        match self.inner {
            DataStreamInner::Reusable(ref chunk) => Some(DataStreamBody::reusable(chunk.clone())),
            DataStreamInner::Streaming { .. } => None,
        }
    }

    #[allow(dead_code)]
    pub(crate) fn into_stream(self) -> DataStream<DataStreamBody> {
        DataStream(self)
    }

    #[allow(dead_code)]
    pub(crate) fn content_length(&self) -> Option<u64> {
        match self.inner {
            DataStreamInner::Reusable(ref bytes) => Some(bytes.len() as u64),
            DataStreamInner::Streaming(ref body) => body.size_hint().exact(),
        }
    }
}

impl Default for DataStreamBody {
    #[inline]
    fn default() -> DataStreamBody {
        DataStreamBody::empty()
    }
}

/*
impl From<hyper::Body> for Body {
    #[inline]
    fn from(body: hyper::Body) -> Body {
        Self {
            inner: Inner::Streaming {
                body: Box::pin(WrapHyper(body)),
            },
        }
    }
}
*/

impl From<Bytes> for DataStreamBody {
    #[inline]
    fn from(bytes: Bytes) -> DataStreamBody {
        DataStreamBody::reusable(bytes)
    }
}

impl From<Vec<u8>> for DataStreamBody {
    #[inline]
    fn from(vec: Vec<u8>) -> DataStreamBody {
        DataStreamBody::reusable(vec.into())
    }
}

impl From<&'static [u8]> for DataStreamBody {
    #[inline]
    fn from(s: &'static [u8]) -> DataStreamBody {
        DataStreamBody::reusable(Bytes::from_static(s))
    }
}

impl From<String> for DataStreamBody {
    #[inline]
    fn from(s: String) -> DataStreamBody {
        DataStreamBody::reusable(s.into())
    }
}

impl From<&'static str> for DataStreamBody {
    #[inline]
    fn from(s: &'static str) -> DataStreamBody {
        s.as_bytes().into()
    }
}

impl From<File> for DataStreamBody {
    #[inline]
    fn from(file: File) -> DataStreamBody {
        DataStreamBody::wrap_stream(ReaderStream::new(file))
    }
}

impl fmt::Debug for DataStreamBody {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Body").finish()
    }
}

impl HttpBody for DataStreamBody {
    type Data = Bytes;
    type Error = crate::error::BodyError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context,
    ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        match self.inner {
            DataStreamInner::Reusable(ref mut bytes) => {
                let out = bytes.split_off(0);
                if out.is_empty() {
                    Poll::Ready(None)
                } else {
                    Poll::Ready(Some(Ok(hyper::body::Frame::data(out))))
                }
            }
            DataStreamInner::Streaming(ref mut body) => {
                Poll::Ready(ready!(Pin::new(body).poll_frame(cx)).map(|opt_chunk| {
                    opt_chunk.map_err(|error| match error.downcast::<BodyError>() {
                        Ok(error) => *error,
                        Err(error) => BodyError::Network(error.to_string()),
                    })
                }))
            }
        }
    }

    fn size_hint(&self) -> http_body::SizeHint {
        match self.inner {
            DataStreamInner::Reusable(ref bytes) => {
                http_body::SizeHint::with_exact(bytes.len() as u64)
            }
            DataStreamInner::Streaming(ref body) => body.size_hint(),
        }
    }

    fn is_end_stream(&self) -> bool {
        match self.inner {
            DataStreamInner::Reusable(ref bytes) => bytes.is_empty(),
            DataStreamInner::Streaming(ref body) => body.is_end_stream(),
        }
    }
}

// ===== impl TotalTimeoutBody =====

#[allow(dead_code)]
pub(crate) fn total_timeout<B>(body: B, timeout: Pin<Box<Sleep>>) -> TotalTimeoutBody<B> {
    TotalTimeoutBody {
        inner: body,
        timeout,
    }
}

#[allow(dead_code)]
pub(crate) fn with_read_timeout<B>(body: B, timeout: Duration) -> ReadTimeoutBody<B> {
    ReadTimeoutBody {
        inner: body,
        sleep: None,
        timeout,
    }
}

impl<B> hyper::body::Body for TotalTimeoutBody<B>
where
    B: hyper::body::Body,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    type Data = B::Data;
    type Error = crate::error::BodyError;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context,
    ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        let this = self.project();
        if let Poll::Ready(()) = this.timeout.as_mut().poll(cx) {
            return Poll::Ready(Some(Err(BodyError::Network(String::from("Timed out")))));
        }
        Poll::Ready(ready!(this.inner.poll_frame(cx)).map(|opt_chunk| {
            opt_chunk.map_err(|_opt| BodyError::Network(String::from("Network error")))
        }))
    }

    #[inline]
    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }

    #[inline]
    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
}

impl<B> hyper::body::Body for ReadTimeoutBody<B>
where
    B: hyper::body::Body,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    type Data = B::Data;
    type Error = crate::error::BodyError;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context,
    ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        let mut this = self.project();

        // Start the `Sleep` if not active.
        let sleep_pinned = if let Some(some) = this.sleep.as_mut().as_pin_mut() {
            some
        } else {
            this.sleep.set(Some(tokio::time::sleep(*this.timeout)));
            this.sleep.as_mut().as_pin_mut().unwrap()
        };

        // Error if the timeout has expired.
        if let Poll::Ready(()) = sleep_pinned.poll(cx) {
            return Poll::Ready(Some(Err(BodyError::Network(String::from("Timed out")))));
        }

        let item = ready!(this.inner.poll_frame(cx)).map(|opt_chunk| {
            opt_chunk.map_err(|_opt| BodyError::Network(String::from("Network error")))
        });
        // a ready frame means timeout is reset
        this.sleep.set(None);
        Poll::Ready(item)
    }

    #[inline]
    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }

    #[inline]
    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
}

#[allow(dead_code)]
pub(crate) type ResponseBody =
    http_body_util::combinators::BoxBody<Bytes, Box<dyn std::error::Error + Send + Sync>>;

#[allow(dead_code)]
pub(crate) fn boxed<B>(body: B) -> ResponseBody
where
    B: hyper::body::Body<Data = Bytes> + Send + Sync + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    use http_body_util::BodyExt;

    body.map_err(box_err).boxed()
}

#[allow(dead_code)]
pub(crate) fn response<B>(
    body: B,
    deadline: Option<Pin<Box<Sleep>>>,
    read_timeout: Option<Duration>,
) -> ResponseBody
where
    B: hyper::body::Body<Data = Bytes> + Send + Sync + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    use http_body_util::BodyExt;

    match (deadline, read_timeout) {
        (Some(total), Some(read)) => {
            let body = with_read_timeout(body, read).map_err(box_err);
            total_timeout(body, total).map_err(box_err).boxed()
        }
        (Some(total), None) => total_timeout(body, total).map_err(box_err).boxed(),
        (None, Some(read)) => with_read_timeout(body, read).map_err(box_err).boxed(),
        (None, None) => body.map_err(box_err).boxed(),
    }
}

fn box_err<E>(err: E) -> Box<dyn std::error::Error + Send + Sync>
where
    E: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    err.into()
}

// ===== impl DataStream =====

impl<B> futures_core::Stream for DataStream<B>
where
    B: HttpBody<Data = Bytes> + Unpin,
{
    type Item = Result<http_body::Frame<Bytes>, B::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<Option<Self::Item>> {
        loop {
            return match ready!(Pin::new(&mut self.0).poll_frame(cx)) {
                Some(Ok(frame)) => {
                    // If it's a DATA frame, keep it
                    if frame.is_data() {
                        Poll::Ready(Some(Ok(frame)))
                    } else {
                        // Skip non-DATA frames (e.g., trailers)
                        continue;
                    }
                }
                Some(Err(err)) => Poll::Ready(Some(Err(err))),
                None => Poll::Ready(None),
            };
        }
    }
}

// ===== impl IntoBytesBody =====

pin_project! {
    struct IntoBytesBody<B> {
        #[pin]
        inner: B,
    }
}

// We can't use `map_frame()` because that loses the hint data (for good reason).
// But we aren't transforming the data.
impl<B> hyper::body::Body for IntoBytesBody<B>
where
    B: hyper::body::Body,
    B::Data: Into<Bytes>,
{
    type Data = Bytes;
    type Error = B::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context,
    ) -> Poll<Option<Result<hyper::body::Frame<Self::Data>, Self::Error>>> {
        match ready!(self.project().inner.poll_frame(cx)) {
            Some(Ok(f)) => Poll::Ready(Some(Ok(f.map_data(Into::into)))),
            Some(Err(e)) => Poll::Ready(Some(Err(e))),
            None => Poll::Ready(None),
        }
    }

    #[inline]
    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }

    #[inline]
    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
}

#[cfg(test)]
mod tests {
    use http_body::Body as _;

    use super::DataStreamBody;

    #[test]
    fn test_as_bytes() {
        let test_data = b"Test body";
        let body = DataStreamBody::from(&test_data[..]);
        assert_eq!(body.as_bytes(), Some(&test_data[..]));
    }

    #[test]
    fn body_exact_length() {
        let empty_body = DataStreamBody::empty();
        assert!(empty_body.is_end_stream());
        assert_eq!(empty_body.size_hint().exact(), Some(0));

        let bytes_body = DataStreamBody::reusable("abc".into());
        assert!(!bytes_body.is_end_stream());
        assert_eq!(bytes_body.size_hint().exact(), Some(3));

        // can delegate even when wrapped
        let stream_body = DataStreamBody::wrap(empty_body);
        assert!(stream_body.is_end_stream());
        assert_eq!(stream_body.size_hint().exact(), Some(0));
    }
}
