use crate::Permit;
use http_body::{Body, Frame, SizeHint};
use pin_project_lite::pin_project;
use std::{
    pin::Pin,
    task::{Context, Poll},
};

pin_project! {
    /// An HTTP body that holds an admission permit until the body terminates.
    ///
    /// The producer is dropped before the permit is released on completion,
    /// error, or wrapper drop. A body reporting an end of stream at construction
    /// releases the permit immediately. This wrapper does not enforce a timeout
    /// or guarantee cancellation of remote work.
    pub struct PermitBody<B, P = Permit> {
        #[pin]
        body: Option<B>,
        permit: Option<P>,
    }
}

impl<B: Body, P> PermitBody<B, P> {
    /// Scope an existing permit to the supplied body.
    pub fn new(body: B, permit: P) -> Self {
        if body.is_end_stream() {
            drop(body);
            drop(permit);
            Self {
                body: None,
                permit: None,
            }
        } else {
            Self {
                body: Some(body),
                permit: Some(permit),
            }
        }
    }
}

impl<B: Body, P> Body for PermitBody<B, P> {
    type Data = B::Data;
    type Error = B::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let mut this = self.project();
        let Some(body) = this.body.as_mut().as_pin_mut() else {
            return Poll::Ready(None);
        };
        let result = body.poll_frame(cx);
        let finished = match &result {
            Poll::Ready(None | Some(Err(_))) => true,
            Poll::Ready(Some(Ok(_))) => this
                .body
                .as_ref()
                .as_pin_ref()
                .is_some_and(|body| body.is_end_stream()),
            Poll::Pending => false,
        };
        if finished {
            this.body.set(None);
            this.permit.take();
        }
        result
    }

    fn is_end_stream(&self) -> bool {
        self.body.as_ref().is_none_or(Body::is_end_stream)
    }

    fn size_hint(&self) -> SizeHint {
        self.body
            .as_ref()
            .map_or_else(|| SizeHint::with_exact(0), Body::size_hint)
    }
}
