use core::future::Future;
use core::pin::Pin;
use core::task::{Context, Poll};

use crate::no_std::Body;

/// Future that resolves to the next frame from a body.
pub struct Frame<'a, T: ?Sized>(pub(crate) &'a mut T);

impl<'a, T: Body + Unpin + ?Sized> Future for Frame<'a, T> {
    type Output = Option<Result<crate::Frame<T::Data>, T::Error>>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut *self.0).poll_frame(cx)
    }
}
