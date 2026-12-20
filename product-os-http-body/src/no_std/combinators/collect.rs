use core::future::Future;
use core::pin::Pin;
use core::task::{Context, Poll};

use crate::no_std::{Body, Collected};

/// Future that collects all frames from a body.
pub struct Collect<B: Body> {
    pub(crate) body: B,
    pub(crate) collected: Option<Collected<B::Data>>,
}

impl<B: Body + Unpin> Unpin for Collect<B> {}

impl<B: Body + Unpin> Future for Collect<B> {
    type Output = Result<Collected<B::Data>, B::Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        loop {
            match Pin::new(&mut this.body).poll_frame(cx) {
                Poll::Ready(Some(Ok(frame))) => {
                    if let Some(collected) = &mut this.collected {
                        collected.push_frame(frame);
                    }
                }
                Poll::Ready(Some(Err(err))) => return Poll::Ready(Err(err)),
                Poll::Ready(None) => {
                    return Poll::Ready(Ok(this.collected.take().unwrap_or_default()));
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}
