use alloc::boxed::Box;
use core::pin::Pin;
use core::task::{Context, Poll};

use bytes::Buf;

use crate::no_std::{Body, SizeHint};

/// A boxed `Body` trait object that is `Send` but not necessarily `Sync`.
pub struct UnsyncBoxBody<D, E> {
    inner: Pin<Box<dyn Body<Data = D, Error = E> + Send>>,
}

impl<D, E> UnsyncBoxBody<D, E> {
    /// Create a new `UnsyncBoxBody`.
    pub fn new<B>(body: B) -> Self
    where
        B: Body<Data = D, Error = E> + Send + 'static,
        D: Buf,
    {
        UnsyncBoxBody {
            inner: Box::pin(body),
        }
    }
}

impl<D: Buf, E> Body for UnsyncBoxBody<D, E> {
    type Data = D;
    type Error = E;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<crate::Frame<Self::Data>, Self::Error>>> {
        self.inner.as_mut().poll_frame(cx)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl<D, E> core::fmt::Debug for UnsyncBoxBody<D, E> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("UnsyncBoxBody").finish()
    }
}
