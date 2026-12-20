use core::convert::Infallible;
use core::pin::Pin;
use core::task::{Context, Poll};

use bytes::Bytes;

use super::{Body, Frame, SizeHint};

/// A body that consists of a single chunk of data.
#[derive(Debug, Clone)]
pub struct Full<D> {
    data: Option<D>,
}

impl<D> Full<D> {
    /// Create a new `Full` body.
    pub fn new(data: D) -> Self {
        Full { data: Some(data) }
    }
}

impl<D: Default> Default for Full<D> {
    fn default() -> Self {
        Full {
            data: Some(D::default()),
        }
    }
}

impl<D: bytes::Buf> Body for Full<D>
where
    D: Clone + Unpin,
{
    type Data = D;
    type Error = Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        match self.get_mut().data.take() {
            Some(data) if data.has_remaining() => Poll::Ready(Some(Ok(Frame::data(data)))),
            _ => Poll::Ready(None),
        }
    }

    fn is_end_stream(&self) -> bool {
        match &self.data {
            Some(data) => !data.has_remaining(),
            None => true,
        }
    }

    fn size_hint(&self) -> SizeHint {
        match &self.data {
            Some(data) => SizeHint::with_exact(data.remaining() as u64),
            None => SizeHint::with_exact(0),
        }
    }
}

impl From<Bytes> for Full<Bytes> {
    fn from(bytes: Bytes) -> Self {
        Full::new(bytes)
    }
}

impl From<alloc::vec::Vec<u8>> for Full<Bytes> {
    fn from(vec: alloc::vec::Vec<u8>) -> Self {
        Full::new(Bytes::from(vec))
    }
}

impl From<&'static [u8]> for Full<Bytes> {
    fn from(slice: &'static [u8]) -> Self {
        Full::new(Bytes::from_static(slice))
    }
}

impl From<alloc::string::String> for Full<Bytes> {
    fn from(s: alloc::string::String) -> Self {
        Full::new(Bytes::from(s))
    }
}

impl From<&'static str> for Full<Bytes> {
    fn from(s: &'static str) -> Self {
        Full::new(Bytes::from_static(s.as_bytes()))
    }
}
