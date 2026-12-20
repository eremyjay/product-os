use core::pin::Pin;
use core::task::{Context, Poll};

use super::{Body, Frame, SizeHint};

/// A body created from a stream of frames.
pub struct StreamBody<S> {
    stream: S,
}

impl<S> StreamBody<S> {
    /// Create a new `StreamBody`.
    pub fn new(stream: S) -> Self {
        StreamBody { stream }
    }
}

impl<S: Unpin> Unpin for StreamBody<S> {}

impl<S, D, E> Body for StreamBody<S>
where
    S: futures_util::Stream<Item = Result<Frame<D>, E>> + Unpin,
    D: bytes::Buf,
{
    type Data = D;
    type Error = E;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        futures_util::StreamExt::poll_next_unpin(&mut self.get_mut().stream, cx)
    }

    fn is_end_stream(&self) -> bool {
        false
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::default()
    }
}

impl<S: core::fmt::Debug> core::fmt::Debug for StreamBody<S> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("StreamBody").finish()
    }
}

/// An adapter that converts a `Body` into a `Stream`.
pub struct BodyStream<B> {
    body: B,
}

impl<B> BodyStream<B> {
    /// Create a new `BodyStream`.
    pub fn new(body: B) -> Self {
        BodyStream { body }
    }
}

impl<B: Body + Unpin> futures_util::Stream for BodyStream<B> {
    type Item = Result<Frame<B::Data>, B::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.body).poll_frame(cx)
    }
}

impl<B: core::fmt::Debug> core::fmt::Debug for BodyStream<B> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("BodyStream").finish()
    }
}
