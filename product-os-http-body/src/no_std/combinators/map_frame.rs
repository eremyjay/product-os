use core::pin::Pin;
use core::task::{Context, Poll};

use bytes::Buf;

use crate::no_std::{Body, SizeHint};

/// Body returned by [`BodyExt::map_frame`].
#[derive(Debug)]
pub struct MapFrame<B, F> {
    inner: B,
    f: F,
}

impl<B, F> MapFrame<B, F> {
    pub(crate) fn new(body: B, f: F) -> Self {
        MapFrame { inner: body, f }
    }
}

impl<B, F, D> Body for MapFrame<B, F>
where
    B: Body + Unpin,
    F: FnMut(crate::Frame<B::Data>) -> crate::Frame<D> + Unpin,
    D: Buf,
{
    type Data = D;
    type Error = B::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<crate::Frame<Self::Data>, Self::Error>>> {
        let this = &mut *self;
        match Pin::new(&mut this.inner).poll_frame(cx) {
            Poll::Ready(Some(Ok(frame))) => Poll::Ready(Some(Ok((this.f)(frame)))),
            Poll::Ready(Some(Err(err))) => Poll::Ready(Some(Err(err))),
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
