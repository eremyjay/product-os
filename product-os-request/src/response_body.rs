//! Shared bounded collection for decoded response bodies.

use alloc::boxed::Box;
use bytes::{Bytes, BytesMut};
use core::{
    pin::Pin,
    task::{Context, Poll},
};
use futures_util::Stream;
use http_body_util::BodyExt;
use product_os_http_body::{Body, BodyError};
use product_os_log_trace::LogTrace;

use crate::ProductOSRequestError;

/// A pull based body shared by buffered and streaming responses. Dropping it
/// also drops the transport or decoder; no task continues reading in the background.
pub(crate) struct ResponseBodyStream {
    inner: Option<Pin<Box<dyn Stream<Item = Result<Bytes, BodyError>> + Send>>>,
    deadline: Option<Pin<Box<tokio::time::Sleep>>>,
    log_trace: LogTrace,
    backend: &'static str,
    operation: Option<&'static str>,
    status: u16,
    started: std::time::Instant,
    byte_count: u64,
    #[cfg(feature = "distributed-tracing")]
    span: Option<product_os_log_trace::spans::Span>,
}

impl ResponseBodyStream {
    fn in_scope<T>(&self, f: impl FnOnce() -> T) -> T {
        #[cfg(feature = "distributed-tracing")]
        if let Some(span) = &self.span {
            return span.in_scope(f);
        }
        f()
    }

    pub(crate) fn new<S>(
        inner: S,
        deadline: Option<tokio::time::Instant>,
        log_trace: LogTrace,
        backend: &'static str,
        operation: Option<&'static str>,
        status: u16,
        started: std::time::Instant,
    ) -> Self
    where
        S: Stream<Item = Result<Bytes, BodyError>> + Send + 'static,
    {
        Self {
            inner: Some(Box::pin(inner)),
            deadline: deadline.map(|deadline| Box::pin(tokio::time::sleep_until(deadline))),
            log_trace,
            backend,
            operation,
            status,
            started,
            byte_count: 0,
            #[cfg(feature = "distributed-tracing")]
            span: operation.map(|_| {
                static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                    product_os_log_trace::spans::SpanDescriptor::new(
                        "http.client.response.body",
                        product_os_log_trace::spans::SpanKind::Internal,
                        &[],
                    );
                product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
            }),
        }
    }

    fn fail(&mut self, reason: &'static str) {
        self.inner.take();
        self.deadline.take();
        if let Some(operation) = self.operation {
            self.in_scope(|| {
                crate::events::emit_stream_failure(
                    &self.log_trace,
                    self.backend,
                    operation,
                    self.status,
                    self.started.elapsed(),
                    self.byte_count,
                    reason,
                )
            });
        }
        #[cfg(feature = "distributed-tracing")]
        if let Some(span) = self.span.take() {
            span.end(product_os_log_trace::spans::SpanOutcome::Failed);
        }
    }
}

impl Stream for ResponseBodyStream {
    type Item = Result<Bytes, BodyError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        use core::future::Future;
        let this = self.get_mut();
        if this.inner.is_none() {
            return Poll::Ready(None);
        }
        if let Some(deadline) = &mut this.deadline {
            if deadline.as_mut().poll(cx).is_ready() {
                this.fail("timeout");
                return Poll::Ready(Some(Err(BodyError::Io(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "response body deadline exceeded",
                )))));
            }
        }
        let inner = this.inner.as_mut().expect("body is present");
        #[cfg(feature = "distributed-tracing")]
        let polled = match &this.span {
            Some(span) => span.in_scope(|| inner.as_mut().poll_next(cx)),
            None => inner.as_mut().poll_next(cx),
        };
        #[cfg(not(feature = "distributed-tracing"))]
        let polled = inner.as_mut().poll_next(cx);
        match polled {
            Poll::Ready(Some(Ok(bytes))) => {
                this.byte_count = this.byte_count.saturating_add(bytes.len() as u64);
                Poll::Ready(Some(Ok(bytes)))
            }
            Poll::Ready(Some(Err(error))) => {
                this.fail(crate::events::io_failure_reason(&error).unwrap_or("body_read_failed"));
                Poll::Ready(Some(Err(error)))
            }
            Poll::Ready(None) => {
                this.inner.take();
                this.deadline.take();
                if let Some(operation) = this.operation {
                    this.in_scope(|| {
                        crate::events::emit_stream_end(
                            &this.log_trace,
                            this.backend,
                            operation,
                            this.status,
                            this.started.elapsed(),
                            this.byte_count,
                            true,
                        )
                    });
                }
                #[cfg(feature = "distributed-tracing")]
                if let Some(span) = this.span.take() {
                    span.end(product_os_log_trace::spans::SpanOutcome::Completed);
                }
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for ResponseBodyStream {
    fn drop(&mut self) {
        if self.inner.is_some() && !std::thread::panicking() {
            if let Some(operation) = self.operation {
                self.in_scope(|| {
                    crate::events::emit_stream_end(
                        &self.log_trace,
                        self.backend,
                        operation,
                        self.status,
                        self.started.elapsed(),
                        self.byte_count,
                        false,
                    )
                });
            }
        }
    }
}

/// Preserve the typed body error while recognizing timeouts from I/O sources.
pub(crate) fn read_error(error: BodyError) -> ProductOSRequestError {
    if crate::events::io_failure_reason(&error) == Some("timeout") {
        ProductOSRequestError::Timeout("response body deadline exceeded".into())
    } else {
        ProductOSRequestError::BodyRead(error)
    }
}

/// Collect data frames incrementally. The limit applies to decoded bytes.
pub(crate) async fn collect<B>(
    body: B,
    limit: Option<usize>,
    map_error: impl Fn(B::Error) -> ProductOSRequestError,
) -> Result<Bytes, ProductOSRequestError>
where
    B: Body<Data = Bytes>,
{
    let mut body = core::pin::pin!(body);
    let mut bytes = BytesMut::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(&map_error)?;
        if let Ok(data) = frame.into_data() {
            if let Some(limit) = limit {
                if data.len() > limit.saturating_sub(bytes.len()) {
                    return Err(ProductOSRequestError::ResponseTooLarge(limit));
                }
            }
            bytes.extend_from_slice(&data);
        }
    }
    Ok(bytes.freeze())
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    #[tokio::test]
    async fn response_body_polls_only_when_the_consumer_reads() {
        let polls = Arc::new(AtomicUsize::new(0));
        let source_polls = polls.clone();
        let source = futures_util::stream::poll_fn(move |_| {
            source_polls.fetch_add(1, Ordering::SeqCst);
            Poll::Ready(Some(Ok(Bytes::from_static(b"chunk"))))
        });
        let mut body = ResponseBodyStream::new(
            source,
            None,
            LogTrace::noop(),
            "test",
            Some("request_stream"),
            200,
            std::time::Instant::now(),
        );
        assert_eq!(body.next().await.unwrap().unwrap(), b"chunk"[..]);
        tokio::task::yield_now().await;
        assert_eq!(polls.load(Ordering::SeqCst), 1);
        assert_eq!(body.next().await.unwrap().unwrap(), b"chunk"[..]);
        assert_eq!(polls.load(Ordering::SeqCst), 2);
    }
}
