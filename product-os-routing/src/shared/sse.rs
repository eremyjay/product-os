//! Backend-neutral Server-Sent Events response types.

use crate::_real_std::fmt::Write as FmtWrite;
use crate::_real_std::pin::Pin;
use crate::_real_std::string::String;
use crate::_real_std::task::{Context, Poll};
use crate::shared::{Body, Bytes, IntoResponse, Response, StatusCode};
use futures_core::Stream;

/// A single Server-Sent Event.
#[derive(Debug, Clone, Default)]
pub struct Event {
    event: Option<String>,
    data: Option<String>,
    id: Option<String>,
    retry: Option<u64>,
    comment: Option<String>,
}

impl Event {
    pub fn data<T: Into<String>>(mut self, value: T) -> Self {
        self.data = Some(value.into());
        self
    }

    /// Serialize a value as JSON and use it as the event data.
    pub fn json_data<T: serde::Serialize>(mut self, value: T) -> Result<Self, serde_json::Error> {
        self.data = Some(serde_json::to_string(&value)?);
        Ok(self)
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

    /// Encode this event using the SSE wire format.
    pub fn finalize(self) -> Bytes {
        let mut output = String::new();
        if let Some(comment) = self.comment {
            for line in comment.split('\n') {
                let _ = writeln!(output, ": {line}");
            }
        }
        if let Some(event) = self.event {
            let _ = writeln!(output, "event: {event}");
        }
        if let Some(data) = self.data {
            for line in data.lines() {
                let _ = writeln!(output, "data: {line}");
            }
        }
        if let Some(id) = self.id {
            let _ = writeln!(output, "id: {id}");
        }
        if let Some(retry) = self.retry {
            let _ = writeln!(output, "retry: {retry}");
        }
        output.push('\n');
        Bytes::from(output)
    }
}

/// Periodic SSE comment configuration.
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

/// SSE response over any pinned or unpinned event stream.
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

    pub fn keep_alive(mut self, keep_alive: KeepAlive) -> Self {
        self.keep_alive = Some(keep_alive);
        self
    }
}

struct SseStream<S> {
    inner: Pin<crate::_real_std::boxed::Box<S>>,
    keep_alive: Option<KeepAlive>,
    timer: Option<Pin<crate::_real_std::boxed::Box<tokio::time::Sleep>>>,
}

impl<S, E> Stream for SseStream<S>
where
    S: Stream<Item = Result<Event, E>>,
    E: Into<crate::_real_std::boxed::Box<dyn core::error::Error + Send + Sync>>,
{
    type Item = Result<Bytes, crate::_real_std::boxed::Box<dyn core::error::Error + Send + Sync>>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = self.get_mut();
        match this.inner.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(event))) => {
                this.timer = None;
                Poll::Ready(Some(Ok(event.finalize())))
            }
            Poll::Ready(Some(Err(error))) => Poll::Ready(Some(Err(error.into()))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => {
                if let Some(keep_alive) = this.keep_alive.as_ref() {
                    let interval = keep_alive.interval;
                    let timer = this.timer.get_or_insert_with(|| {
                        crate::_real_std::boxed::Box::pin(tokio::time::sleep(interval))
                    });
                    if core::future::Future::poll(timer.as_mut(), cx).is_ready() {
                        this.timer = None;
                        let text = this.keep_alive.as_ref().unwrap().text.clone();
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
    S: Stream<Item = Result<Event, E>> + Send + 'static,
    E: Into<crate::_real_std::boxed::Box<dyn core::error::Error + Send + Sync>> + Send + 'static,
{
    fn into_response(self) -> Response {
        let stream = SseStream {
            inner: crate::_real_std::boxed::Box::pin(self.stream),
            keep_alive: self.keep_alive,
            timer: None,
        };
        let response = Response::new(Body::new_stream(stream));
        let mut response = response;
        *response.status_mut() = StatusCode::OK;
        response
            .headers_mut()
            .insert("content-type", "text/event-stream".parse().unwrap());
        response
            .headers_mut()
            .insert("cache-control", "no-cache".parse().unwrap());
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::_real_std::convert::Infallible;
    use crate::_real_std::future::poll_fn;
    use crate::_real_std::task::Poll;
    use product_os_http_body::{Body as _, BodyExt};

    #[test]
    fn event_encodes_all_fields_and_multiline_data() {
        let bytes = Event::default()
            .event("update")
            .data("one\ntwo")
            .id("42")
            .retry(core::time::Duration::from_millis(250))
            .comment("heartbeat")
            .finalize();
        assert_eq!(
            bytes,
            ": heartbeat\nevent: update\ndata: one\ndata: two\nid: 42\nretry: 250\n\n"
        );
    }

    #[tokio::test]
    async fn shared_sse_stream_accepts_pinned_sources() {
        let stream =
            crate::_real_std::boxed::Box::pin(futures_util::stream::iter([Ok::<_, Infallible>(
                Event::default().data("ready"),
            )]));
        let response = Sse::new(stream).into_response();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "text/event-stream");
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(bytes, "data: ready\n\n");
    }

    #[tokio::test]
    async fn keep_alive_emits_comments_without_buffering() {
        let stream = futures_util::stream::pending::<Result<Event, Infallible>>();
        let mut body = Sse::new(stream)
            .keep_alive(
                KeepAlive::new()
                    .interval(core::time::Duration::from_millis(1))
                    .text("tick"),
            )
            .into_response()
            .into_body();
        let next = poll_fn(|cx| match Pin::new(&mut body).poll_frame(cx) {
            Poll::Ready(frame) => Poll::Ready(frame),
            Poll::Pending => Poll::Pending,
        });
        let frame = tokio::time::timeout(core::time::Duration::from_secs(1), next)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(frame.into_data().unwrap(), ": tick\n\n");
    }
}
