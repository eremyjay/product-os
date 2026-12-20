use core::fmt;
use core::pin::Pin;
use core::task::{Context, Poll};

use super::{Body, Frame, SizeHint};

/// A body wrapper that limits the number of bytes that can be read.
#[derive(Debug)]
pub struct Limited<B> {
    inner: B,
    remaining: usize,
}

impl<B> Limited<B> {
    /// Create a new `Limited` with the given limit.
    pub fn new(inner: B, limit: usize) -> Self {
        Limited {
            inner,
            remaining: limit,
        }
    }
}

impl<B: Body + Unpin> Body for Limited<B> {
    type Data = B::Data;
    type Error = LengthLimitError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let this = &mut *self;
        match Pin::new(&mut this.inner).poll_frame(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    let len = bytes::Buf::remaining(data);
                    if len > this.remaining {
                        return Poll::Ready(Some(Err(LengthLimitError)));
                    }
                    this.remaining -= len;
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(_))) => Poll::Ready(Some(Err(LengthLimitError))),
        }
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        let inner = self.inner.size_hint();
        let mut hint = SizeHint::new();
        hint.set_lower(core::cmp::min(inner.lower(), self.remaining as u64));
        if let Some(upper) = inner.upper() {
            hint.set_upper(core::cmp::min(upper, self.remaining as u64));
        } else {
            hint.set_upper(self.remaining as u64);
        }
        hint
    }
}

/// Error returned when a body exceeds its length limit.
#[derive(Debug)]
pub struct LengthLimitError;

impl fmt::Display for LengthLimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("length limit exceeded")
    }
}

impl core::error::Error for LengthLimitError {}
