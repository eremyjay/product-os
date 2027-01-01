//! Flow-native Server-Sent Events (SSE) implementation.
//!
//! Provides `Event` and `Sse` types that work with the Flow framework's
//! streaming body support, without depending on Axum.

use std::fmt::Write as FmtWrite;
use std::pin::Pin;
use std::prelude::v1::*;
use std::task::{Context, Poll};

use product_os_http_body::Bytes;

use super::core::body::{Body, Response};
use super::core::response::IntoResponse;

/// A single SSE event.
///
/// Build events using the builder pattern:
/// ```ignore
/// Event::default().event("message").data("hello world").id("1")
/// ```
#[derive(Debug, Clone, Default)]
pub struct Event {
    event: Option<String>,
    data: Option<String>,
    id: Option<String>,
    retry: Option<u64>,
    comment: Option<String>,
}

// Treat CRLF as one break before normalizing standalone CR.
fn normalize_lines(value: &str) -> std::borrow::Cow<'_, str> {
    if value.contains('\r') {
        value.replace("\r\n", "\n").replace('\r', "\n").into()
    } else {
        value.into()
    }
}

fn valid_field(value: &str) -> bool {
    !value.contains(['\r', '\n', '\0'])
}

impl Event {
    pub fn data<T: Into<String>>(mut self, value: T) -> Self {
        self.data = Some(value.into());
        self
    }

    pub fn event<T: Into<String>>(mut self, value: T) -> Self {
        self.event = Some(value.into());
        self
    }

    pub fn id<T: Into<String>>(mut self, value: T) -> Self {
        self.id = Some(value.into());
        self
    }

    pub fn retry(mut self, duration: core::time::Duration) -> Self {
        self.retry = Some(duration.as_millis().min(u64::MAX as u128) as u64);
        self
    }

    pub fn comment<T: Into<String>>(mut self, value: T) -> Self {
        self.comment = Some(value.into());
        self
    }

    /// Serialize this event into SSE wire format.
    /// Event names and IDs containing CR, LF, or NUL are omitted.
    pub fn finalize(self) -> Bytes {
        let mut buf = String::new();

        if let Some(ref comment) = self.comment {
            for line in normalize_lines(comment).split('\n') {
                let _ = write!(buf, ": {}\n", line);
            }
        }
        if let Some(event) = self.event.as_deref().filter(|s| valid_field(s)) {
            let _ = write!(buf, "event: {}\n", event);
        }
        if let Some(ref data) = self.data {
            for line in normalize_lines(data).lines() {
                let _ = write!(buf, "data: {}\n", line);
            }
        }
        if let Some(id) = self.id.as_deref().filter(|s| valid_field(s)) {
            let _ = write!(buf, "id: {}\n", id);
        }
        if let Some(millis) = self.retry {
            let _ = write!(buf, "retry: {}\n", millis);
        }

        buf.push('\n');
        Bytes::from(buf)
    }
}

/// Configuration for periodic SSE keep-alive comments.
#[derive(Debug, Clone)]
pub struct KeepAlive {
    interval: core::time::Duration,
    text: String,
}

impl Default for KeepAlive {
    fn default() -> Self {
        Self::new()
    }
}

impl KeepAlive {
    pub fn new() -> Self {
        Self {
            interval: core::time::Duration::from_secs(15),
            text: String::new(),
        }
    }

    pub fn interval(mut self, interval: core::time::Duration) -> Self {
        self.interval = interval;
        self
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }
}

/// SSE response that streams events to the client.
///
/// Wraps a `Stream` of `Result<Event, E>` and implements `IntoResponse`
/// with `Content-Type: text/event-stream`.
pub struct Sse<S> {
    stream: S,
    keep_alive: Option<KeepAlive>,
}

impl<S> Sse<S> {
    pub fn new(stream: S) -> Self {
        Self {
            stream,
            keep_alive: None,
        }
    }

    /// Set a keep-alive configuration for this SSE stream.
    ///
    pub fn keep_alive(mut self, keep_alive: KeepAlive) -> Self {
        self.keep_alive = Some(keep_alive);
        self
    }
}

/// Adapter stream that maps `Result<Event, E>` to `Result<Bytes, BoxError>`.
struct SseStream<S> {
    inner: Pin<Box<S>>,
    keep_alive: Option<KeepAlive>,
    timer: Option<Pin<Box<tokio::time::Sleep>>>,
}

impl<S, E> futures_core::Stream for SseStream<S>
where
    S: futures_core::Stream<Item = Result<Event, E>>,
    E: Into<Box<dyn core::error::Error + Send + Sync>>,
{
    type Item = Result<Bytes, Box<dyn core::error::Error + Send + Sync>>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match self.inner.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(event))) => {
                self.timer = None;
                Poll::Ready(Some(Ok(event.finalize())))
            }
            Poll::Ready(Some(Err(e))) => Poll::Ready(Some(Err(e.into()))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => {
                if let Some(keep_alive) = self.keep_alive.as_ref() {
                    let interval = keep_alive.interval;
                    let timer = self
                        .timer
                        .get_or_insert_with(|| Box::pin(tokio::time::sleep(interval)));
                    if core::future::Future::poll(timer.as_mut(), cx).is_ready() {
                        self.timer = None;
                        let text = self.keep_alive.as_ref().unwrap().text.clone();
                        return Poll::Ready(Some(Ok(Event::default().comment(text).finalize())));
                    }
                }
                Poll::Pending
            }
        }
    }
}

impl<S, E> IntoResponse for Sse<S>
where
    S: futures_core::Stream<Item = Result<Event, E>> + Send + 'static,
    E: Into<Box<dyn core::error::Error + Send + Sync>> + Send + 'static,
{
    fn into_response(self) -> Response {
        let byte_stream = SseStream {
            inner: Box::pin(self.stream),
            keep_alive: self.keep_alive,
            timer: None,
        };
        let body = Body::new_stream(byte_stream);

        product_os_http::Response::builder()
            .status(product_os_http::StatusCode::OK)
            .header("content-type", "text/event-stream")
            .header("cache-control", "no-cache")
            .header("connection", "keep-alive")
            .body(body)
            .unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefixes_each_data_and_comment_line() {
        let bytes = Event::default()
            .comment("a\rb\nc\r\nd")
            .event("update")
            .data("one\revent: two\nid: three\r\nretry: 4")
            .id("5")
            .finalize();
        assert_eq!(
            bytes.as_ref(),
            b": a\n: b\n: c\n: d\nevent: update\ndata: one\ndata: event: two\ndata: id: three\ndata: retry: 4\nid: 5\n\n"
        );
    }

    #[test]
    fn omits_invalid_single_line_fields() {
        for value in ["a\rb", "a\nb", "a\r\nb", "a\0b"] {
            let bytes = Event::default()
                .event(value)
                .data("ok")
                .id(value)
                .finalize();
            assert_eq!(bytes.as_ref(), b"data: ok\n\n");
        }
    }
}
