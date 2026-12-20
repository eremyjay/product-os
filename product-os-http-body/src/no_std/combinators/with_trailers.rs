use core::pin::Pin;
use core::task::{Context, Poll};

use crate::no_std::{Body, SizeHint};

/// Body returned by [`BodyExt::with_trailers`].
pub struct WithTrailers<B, F> {
    body: B,
    trailers: Option<F>,
}

impl<B, F> WithTrailers<B, F> {
    pub(crate) fn new(body: B, trailers: F) -> Self {
        WithTrailers {
            body,
            trailers: Some(trailers),
        }
    }
}

impl<B, F> Body for WithTrailers<B, F>
where
    B: Body + Unpin,
    F: core::future::Future<Output = Option<Result<product_os_http::HeaderMap, B::Error>>> + Unpin,
{
    type Data = B::Data;
    type Error = B::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<crate::Frame<Self::Data>, Self::Error>>> {
        let this = &mut *self;

        match Pin::new(&mut this.body).poll_frame(cx) {
            Poll::Ready(Some(result)) => Poll::Ready(Some(result)),
            Poll::Ready(None) => {
                if let Some(trailers_fut) = &mut this.trailers {
                    match Pin::new(trailers_fut).poll(cx) {
                        Poll::Ready(Some(Ok(map))) => {
                            this.trailers = None;
                            Poll::Ready(Some(Ok(crate::Frame::trailers(map))))
                        }
                        Poll::Ready(Some(Err(err))) => {
                            this.trailers = None;
                            Poll::Ready(Some(Err(err)))
                        }
                        Poll::Ready(None) => {
                            this.trailers = None;
                            Poll::Ready(None)
                        }
                        Poll::Pending => Poll::Pending,
                    }
                } else {
                    Poll::Ready(None)
                }
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.body.is_end_stream() && self.trailers.is_none()
    }

    fn size_hint(&self) -> SizeHint {
        self.body.size_hint()
    }
}

impl<B: core::fmt::Debug, F> core::fmt::Debug for WithTrailers<B, F> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("WithTrailers")
            .field("body", &self.body)
            .finish()
    }
}
