use core::pin::Pin;
use core::task::{Context, Poll};

use crate::no_std::{Body, SizeHint};

/// Body returned by [`BodyExt::map_err`].
#[derive(Debug)]
pub struct MapErr<B, F> {
    inner: B,
    f: F,
}

impl<B, F> MapErr<B, F> {
    pub(crate) fn new(body: B, f: F) -> Self {
        MapErr { inner: body, f }
    }
}

impl<B, F, E> Body for MapErr<B, F>
where
    B: Body + Unpin,
    F: FnMut(B::Error) -> E + Unpin,
{
    type Data = B::Data;
    type Error = E;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<crate::Frame<Self::Data>, Self::Error>>> {
        let this = &mut *self;
        match Pin::new(&mut this.inner).poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => Poll::Ready(Some(Ok(frame))),
            Poll::Ready(Some(Err(err))) => Poll::Ready(Some(Err((this.f)(err)))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}
