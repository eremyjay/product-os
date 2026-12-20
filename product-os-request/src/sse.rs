//! Incremental server-sent events and opt-in GET subscriptions.
//!
//! Parsing follows the HTML event-stream format. Existing responses may use any
//! HTTP method. Only the separate subscription API can reconnect.

use crate::http_client::{header, HeaderMap, HeaderValue, HttpClient, HttpError, HttpResponse};
use bytes::Bytes;
use futures_util::{stream, Stream, StreamExt};
use std::{
    borrow::ToOwned,
    boxed::Box,
    fmt,
    pin::Pin,
    string::String,
    task::{Context, Poll},
    time::{Duration, Instant},
    vec::Vec,
};
use tokio::time::{sleep, Sleep};
use url::Url;

/// A parsed event. Data lines are joined with a newline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SseEvent {
    /// Event name, defaulting to `message`.
    pub event_type: String,
    /// Event payload, including an empty string for an empty data field.
    pub data: String,
    /// Most recently dispatched event ID, or an empty string.
    pub last_event_id: String,
    /// Most recent server reconnection hint.
    pub retry: Option<Duration>,
}

/// Failures in the HTTP connection or event stream.
pub enum SseError {
    /// Invalid limits, durations or subscription settings.
    InvalidOptions,
    /// The subscription URL is invalid or contains credentials or a fragment.
    InvalidUrl,
    /// The response was not HTTP 200.
    Status(u16),
    /// The response lacks a valid text/event-stream content type.
    ContentType,
    /// A line exceeded the configured byte limit.
    LineTooLarge,
    /// An event's data exceeded the configured byte limit.
    EventTooLarge,
    /// The encoded response body exceeded the configured total byte limit.
    StreamTooLarge,
    /// An HTTP request failed.
    Http(HttpError),
    /// Reading the response body failed.
    Body(HttpError),
    /// No response body chunk arrived within the idle deadline.
    IdleTimeout,
    /// The connection and response headers exceeded the subscription deadline.
    HandshakeTimeout,
    /// A resume ID cannot be represented as an HTTP header.
    InvalidLastEventId,
    /// The configured number of reconnection attempts was reached.
    RetryExhausted,
}

impl fmt::Debug for SseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidOptions => f.write_str("InvalidOptions"),
            Self::InvalidUrl => f.write_str("InvalidUrl"),
            Self::Status(status) => f.debug_tuple("Status").field(status).finish(),
            Self::ContentType => f.write_str("ContentType"),
            Self::LineTooLarge => f.write_str("LineTooLarge"),
            Self::EventTooLarge => f.write_str("EventTooLarge"),
            Self::StreamTooLarge => f.write_str("StreamTooLarge"),
            Self::Http(_) => f.write_str("Http(<redacted>)"),
            Self::Body(_) => f.write_str("Body(<redacted>)"),
            Self::IdleTimeout => f.write_str("IdleTimeout"),
            Self::HandshakeTimeout => f.write_str("HandshakeTimeout"),
            Self::InvalidLastEventId => f.write_str("InvalidLastEventId"),
            Self::RetryExhausted => f.write_str("RetryExhausted"),
        }
    }
}

impl fmt::Display for SseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Status(status) => write!(f, "SSE HTTP status {status}"),
            Self::Http(_) => f.write_str("SSE HTTP request failed"),
            Self::Body(_) => f.write_str("SSE response body failed"),
            other => write!(f, "SSE error: {other:?}"),
        }
    }
}

impl std::error::Error for SseError {}

/// Bounds for parsing and optionally waiting for the next body chunk.
#[derive(Clone, Debug)]
pub struct SseOptions {
    /// Maximum encoded bytes in one line.
    pub max_line_bytes: usize,
    /// Maximum UTF-8 bytes in the accumulated data buffer, including newlines.
    pub max_event_bytes: usize,
    /// Maximum time waiting for a body chunk while the stream is being polled.
    pub idle_timeout: Option<Duration>,
}

impl Default for SseOptions {
    fn default() -> Self {
        Self {
            max_line_bytes: 64 << 10,
            max_event_bytes: 1 << 20,
            idle_timeout: None,
        }
    }
}

fn valid_duration(duration: Duration) -> bool {
    !duration.is_zero() && Instant::now().checked_add(duration).is_some()
}

impl SseOptions {
    fn validate(&self) -> Result<(), SseError> {
        if self.max_line_bytes == 0
            || self.max_event_bytes == 0
            || self
                .idle_timeout
                .is_some_and(|value| !valid_duration(value))
        {
            return Err(SseError::InvalidOptions);
        }
        Ok(())
    }
}

struct Decoder {
    options: SseOptions,
    line: Vec<u8>,
    first_line: bool,
    skip_lf: bool,
    data: String,
    event_type: String,
    id_buffer: String,
    last_event_id: String,
    retry: Option<Duration>,
}

impl Decoder {
    fn new(options: SseOptions, last_event_id: String, retry: Option<Duration>) -> Self {
        Self {
            options,
            line: Vec::new(),
            first_line: true,
            skip_lf: false,
            data: String::new(),
            event_type: String::new(),
            id_buffer: last_event_id.clone(),
            last_event_id,
            retry,
        }
    }

    fn byte(&mut self, byte: u8) -> Result<Option<SseEvent>, SseError> {
        if self.skip_lf {
            self.skip_lf = false;
            if byte == b'\n' {
                return Ok(None);
            }
        }
        if byte == b'\r' || byte == b'\n' {
            self.skip_lf = byte == b'\r';
            let line = std::mem::take(&mut self.line);
            let line = if self.first_line {
                self.first_line = false;
                line.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&line)
            } else {
                &line
            };
            // A UTF-8 sequence cannot span an ASCII line separator.
            let line = String::from_utf8_lossy(line);
            return self.process_line(&line);
        }
        if self.line.len() >= self.options.max_line_bytes {
            return Err(SseError::LineTooLarge);
        }
        self.line.push(byte);
        Ok(None)
    }

    fn process_line(&mut self, line: &str) -> Result<Option<SseEvent>, SseError> {
        if line.is_empty() {
            self.last_event_id.clone_from(&self.id_buffer);
            let event_type = std::mem::take(&mut self.event_type);
            if self.data.is_empty() {
                return Ok(None);
            }
            // Each data field adds one newline.
            self.data.pop();
            return Ok(Some(SseEvent {
                event_type: if event_type.is_empty() {
                    "message".into()
                } else {
                    event_type
                },
                data: std::mem::take(&mut self.data),
                last_event_id: self.last_event_id.clone(),
                retry: self.retry,
            }));
        }
        if line.starts_with(':') {
            return Ok(None);
        }
        let (field, value) = match line.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (line, ""),
        };
        match field {
            "data" => {
                let size = self
                    .data
                    .len()
                    .checked_add(value.len())
                    .and_then(|n| n.checked_add(1));
                if size.is_none_or(|size| size > self.options.max_event_bytes) {
                    return Err(SseError::EventTooLarge);
                }
                self.data.push_str(value);
                self.data.push('\n');
            }
            "event" => self.event_type = value.into(),
            "id" if !value.contains('\0') => self.id_buffer = value.into(),
            "retry" if !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()) => {
                let millis = value.bytes().fold(0u64, |n, b| {
                    n.saturating_mul(10).saturating_add(u64::from(b - b'0'))
                });
                self.retry = Some(Duration::from_millis(millis));
            }
            _ => {}
        }
        Ok(None)
    }
}

type BodyStream = Pin<Box<dyn Stream<Item = Result<Bytes, HttpError>> + Send>>;

/// A pull-based event stream. Dropping it releases the response body.
pub struct SseStream {
    body: Option<BodyStream>,
    decoder: Decoder,
    chunk: Bytes,
    offset: usize,
    idle: Option<Pin<Box<Sleep>>>,
    remaining_bytes: Option<usize>,
}

impl SseStream {
    /// Validate and parse an existing HTTP response. Its HTTP deadline remains in force.
    pub fn from_response(response: HttpResponse, options: SseOptions) -> Result<Self, SseError> {
        Self::from_response_with_state(response, options, String::new(), None)
    }

    fn from_response_with_state(
        response: HttpResponse,
        options: SseOptions,
        last_event_id: String,
        retry: Option<Duration>,
    ) -> Result<Self, SseError> {
        options.validate()?;
        if response.status().as_u16() != 200 {
            return Err(SseError::Status(response.status().as_u16()));
        }
        let mut values = response.headers().get_all(header::CONTENT_TYPE).iter();
        let media_type = values
            .next()
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<mime::Mime>().ok());
        if values.next().is_some()
            || !media_type
                .is_some_and(|m| m.essence_str().eq_ignore_ascii_case("text/event-stream"))
        {
            return Err(SseError::ContentType);
        }
        Ok(Self {
            body: Some(response.bytes_stream()),
            decoder: Decoder::new(options, last_event_id, retry),
            chunk: Bytes::new(),
            offset: 0,
            idle: None,
            remaining_bytes: None,
        })
    }

    /// Limit the total decoded HTTP body bytes, including comments and fields.
    /// The limit is enforced as chunks arrive.
    pub fn with_byte_limit(mut self, limit: usize) -> Self {
        self.remaining_bytes = Some(limit);
        self
    }

    /// The ID committed at the most recent blank line.
    pub fn last_event_id(&self) -> &str {
        &self.decoder.last_event_id
    }

    /// The latest valid retry hint, including hints received without an event.
    pub fn retry_hint(&self) -> Option<Duration> {
        self.decoder.retry
    }

    fn finish(&mut self) {
        self.body.take();
        self.chunk = Bytes::new();
        self.idle.take();
    }
}

impl Stream for SseStream {
    type Item = Result<SseEvent, SseError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        use std::future::Future;
        let this = self.get_mut();
        let mut budget = 64 * 1024;
        loop {
            if this.body.is_none() {
                return Poll::Ready(None);
            }
            while this.offset < this.chunk.len() {
                let byte = this.chunk[this.offset];
                this.offset += 1;
                match this.decoder.byte(byte) {
                    Ok(Some(event)) => return Poll::Ready(Some(Ok(event))),
                    Ok(None) => {}
                    Err(error) => {
                        this.finish();
                        return Poll::Ready(Some(Err(error)));
                    }
                }
                budget -= 1;
                if budget == 0 {
                    cx.waker().wake_by_ref();
                    return Poll::Pending;
                }
            }
            this.chunk = Bytes::new();
            this.offset = 0;
            let Some(body) = this.body.as_mut() else {
                return Poll::Ready(None);
            };
            match body.as_mut().poll_next(cx) {
                Poll::Ready(Some(Ok(chunk))) => {
                    if let Some(remaining) = &mut this.remaining_bytes {
                        let Some(next) = remaining.checked_sub(chunk.len()) else {
                            this.finish();
                            return Poll::Ready(Some(Err(SseError::StreamTooLarge)));
                        };
                        *remaining = next;
                    }
                    this.idle.take();
                    this.chunk = chunk;
                    // Empty chunks must also yield cooperatively.
                    budget -= 1;
                    if budget == 0 {
                        cx.waker().wake_by_ref();
                        return Poll::Pending;
                    }
                }
                Poll::Ready(Some(Err(error))) => {
                    this.finish();
                    return Poll::Ready(Some(Err(SseError::Body(error))));
                }
                Poll::Ready(None) => {
                    // An incomplete event is discarded at EOF.
                    this.finish();
                    return Poll::Ready(None);
                }
                Poll::Pending => {
                    if let Some(duration) = this.decoder.options.idle_timeout {
                        let timer = this.idle.get_or_insert_with(|| Box::pin(sleep(duration)));
                        if timer.as_mut().poll(cx).is_ready() {
                            this.finish();
                            return Poll::Ready(Some(Err(SseError::IdleTimeout)));
                        }
                    }
                    return Poll::Pending;
                }
            }
        }
    }
}

/// Bounded reconnection policy for GET subscriptions.
#[derive(Clone, Debug)]
pub struct ReconnectOptions {
    /// Maximum reconnection attempts over the entire subscription.
    pub max_retries: usize,
    /// Initial exponential backoff when the server has supplied no hint.
    pub initial_delay: Duration,
    /// Lower bound for server hints and backoff.
    pub min_delay: Duration,
    /// Upper bound for server hints and backoff.
    pub max_delay: Duration,
}

impl Default for ReconnectOptions {
    fn default() -> Self {
        Self {
            max_retries: 5,
            initial_delay: Duration::from_secs(1),
            min_delay: Duration::from_millis(100),
            max_delay: Duration::from_secs(30),
        }
    }
}

/// Settings for an opt-in GET subscription.
#[derive(Clone)]
pub struct SubscriptionOptions {
    /// Parsing limits and body idle timeout.
    pub parser: SseOptions,
    /// Reconnect after EOF or transient failures when configured.
    pub reconnect: Option<ReconnectOptions>,
    /// Additional headers for the original URL. Accept and Last-Event-ID are managed.
    pub headers: HeaderMap,
    /// Resume from this ID on the first request.
    pub initial_last_event_id: String,
    /// Deadline for each connection and response headers.
    pub handshake_timeout: Duration,
}

impl Default for SubscriptionOptions {
    fn default() -> Self {
        Self {
            parser: SseOptions {
                idle_timeout: Some(Duration::from_secs(60)),
                ..SseOptions::default()
            },
            reconnect: None,
            headers: HeaderMap::new(),
            initial_last_event_id: String::new(),
            handshake_timeout: Duration::from_secs(15),
        }
    }
}

fn resume_header(id: &str) -> Result<HeaderValue, SseError> {
    let mut value =
        HeaderValue::from_bytes(id.as_bytes()).map_err(|_| SseError::InvalidLastEventId)?;
    value.set_sensitive(true);
    Ok(value)
}

impl SubscriptionOptions {
    fn validate(&self) -> Result<(), SseError> {
        self.parser.validate()?;
        if !valid_duration(self.handshake_timeout)
            || self.headers.contains_key(header::ACCEPT)
            || self.headers.contains_key("last-event-id")
            || self.headers.contains_key(header::HOST)
            || self.reconnect.as_ref().is_some_and(|policy| {
                policy.max_retries == 0
                    || !valid_duration(policy.min_delay)
                    || !valid_duration(policy.initial_delay)
                    || !valid_duration(policy.max_delay)
                    || policy.min_delay > policy.initial_delay
                    || policy.initial_delay > policy.max_delay
            })
        {
            return Err(SseError::InvalidOptions);
        }
        if self.initial_last_event_id.len() > self.parser.max_line_bytes {
            return Err(SseError::InvalidLastEventId);
        }
        resume_header(&self.initial_last_event_id)?;
        Ok(())
    }
}

struct SubscriptionState {
    client: HttpClient,
    url: String,
    options: SubscriptionOptions,
    active: Option<SseStream>,
    last_event_id: String,
    retry_hint: Option<Duration>,
    retries: usize,
    done: bool,
}

impl SubscriptionState {
    async fn open(&mut self) -> Result<Option<SseStream>, SseError> {
        let mut headers = self.options.headers.clone();
        headers.insert(
            header::ACCEPT,
            HeaderValue::from_static("text/event-stream"),
        );
        if !self.last_event_id.is_empty() {
            headers.insert("last-event-id", resume_header(&self.last_event_id)?);
        }
        // A subscription has an explicit header deadline and an optional idle
        // deadline. The HTTP total deadline does not bound its lifetime.
        let request = self.client.get(&self.url).headers(headers);
        let response = tokio::time::timeout(self.options.handshake_timeout, request.send())
            .await
            .map_err(|_| SseError::HandshakeTimeout)?
            .map_err(SseError::Http)?;
        if response.status().as_u16() == 204 {
            return Ok(None);
        }
        SseStream::from_response_with_state(
            response,
            self.options.parser.clone(),
            self.last_event_id.clone(),
            self.retry_hint,
        )
        .map(Some)
    }

    async fn retry(&mut self) -> Result<bool, SseError> {
        let Some(policy) = &self.options.reconnect else {
            return Ok(false);
        };
        if self.retries >= policy.max_retries {
            return Err(SseError::RetryExhausted);
        }
        let multiplier = 1u32
            .checked_shl(self.retries.min(31) as u32)
            .unwrap_or(u32::MAX);
        let delay = self
            .retry_hint
            .unwrap_or_else(|| policy.initial_delay.saturating_mul(multiplier))
            .clamp(policy.min_delay, policy.max_delay);
        self.retries += 1;
        sleep(delay).await;
        Ok(true)
    }

    async fn next(mut self) -> Option<(Result<SseEvent, SseError>, Self)> {
        if self.done {
            return None;
        }
        loop {
            if let Some(stream) = &mut self.active {
                let result = stream.next().await;
                self.last_event_id = stream.last_event_id().to_owned();
                self.retry_hint = stream.retry_hint();
                match result {
                    Some(Ok(event)) => return Some((Ok(event), self)),
                    Some(Err(error)) => {
                        self.active.take();
                        if !retryable(&error) || self.options.reconnect.is_none() {
                            self.done = true;
                            return Some((Err(error), self));
                        }
                    }
                    None => {
                        self.active.take();
                        self.options.reconnect.as_ref()?;
                    }
                }
                if let Err(error) = self.retry().await {
                    self.done = true;
                    return Some((Err(error), self));
                }
            }

            match self.open().await {
                Ok(Some(stream)) => self.active = Some(stream),
                Ok(None) => return None,
                Err(error) => {
                    if retryable(&error) && self.options.reconnect.is_some() {
                        if let Err(exhausted) = self.retry().await {
                            self.done = true;
                            return Some((Err(exhausted), self));
                        }
                    } else {
                        self.done = true;
                        return Some((Err(error), self));
                    }
                }
            }
        }
    }
}

fn retryable(error: &SseError) -> bool {
    matches!(
        error,
        SseError::Status(408 | 429 | 500..=599)
            | SseError::Body(_)
            | SseError::IdleTimeout
            | SseError::HandshakeTimeout
            | SseError::Http(HttpError::Request(
                crate::ProductOSRequestError::Connection | crate::ProductOSRequestError::Timeout(_)
            ))
    )
}

/// A lazy GET subscription. Dropping it cancels reads, backoff and pending requests.
pub struct SseSubscription {
    inner: Pin<Box<dyn Stream<Item = Result<SseEvent, SseError>> + Send>>,
}

impl Stream for SseSubscription {
    type Item = Result<SseEvent, SseError>;

    fn poll_next(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.get_mut().inner.as_mut().poll_next(cx)
    }
}

impl HttpClient {
    /// Subscribe to an HTTP event stream using GET. Redirects are returned as
    /// errors. HTTP 204 ends the stream. Reconnection is disabled by default.
    pub fn subscribe_sse(
        &self,
        destination: &str,
        options: SubscriptionOptions,
    ) -> Result<SseSubscription, SseError> {
        options.validate()?;
        let url = Url::parse(destination).map_err(|_| SseError::InvalidUrl)?;
        if !matches!(url.scheme(), "http" | "https")
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
            || url.fragment().is_some()
        {
            return Err(SseError::InvalidUrl);
        }
        let state = SubscriptionState {
            client: self.sse_client().map_err(SseError::Http)?,
            url: url.into(),
            last_event_id: options.initial_last_event_id.clone(),
            options,
            active: None,
            retry_hint: None,
            retries: 0,
            done: false,
        };
        Ok(SseSubscription {
            inner: Box::pin(stream::unfold(state, SubscriptionState::next)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;

    fn chunks(parts: Vec<Bytes>, options: SseOptions) -> SseStream {
        SseStream {
            body: Some(Box::pin(stream::iter(parts.into_iter().map(Ok)))),
            decoder: Decoder::new(options, String::new(), None),
            chunk: Bytes::new(),
            offset: 0,
            idle: None,
            remaining_bytes: None,
        }
    }

    async fn collect(mut stream: SseStream) -> (Vec<SseEvent>, String, Option<Duration>) {
        let mut events = Vec::new();
        while let Some(event) = stream.next().await {
            events.push(event.unwrap());
        }
        (events, stream.last_event_id().into(), stream.retry_hint())
    }

    #[tokio::test]
    async fn every_chunk_boundary_and_line_ending() {
        let input = concat!(
            "\u{feff}: comment\r\n",
            "id: 42\r",
            "retry: 150\n",
            "event: update\r\n",
            "data: café 🦀\r\n",
            "data: second\r\n\r\n",
            "id: bad\0id\n",
            "retry: +3\n",
            "unknown: ignored\n",
            "data\n\n",
            "id:\n\n",
            "data: final\n\n",
            "data: incomplete\n"
        )
        .as_bytes();
        let expected = vec![
            SseEvent {
                event_type: "update".into(),
                data: "café 🦀\nsecond".into(),
                last_event_id: "42".into(),
                retry: Some(Duration::from_millis(150)),
            },
            SseEvent {
                event_type: "message".into(),
                data: "".into(),
                last_event_id: "42".into(),
                retry: Some(Duration::from_millis(150)),
            },
            SseEvent {
                event_type: "message".into(),
                data: "final".into(),
                last_event_id: "".into(),
                retry: Some(Duration::from_millis(150)),
            },
        ];
        for split in 0..=input.len() {
            let parts = vec![
                Bytes::copy_from_slice(&input[..split]),
                Bytes::copy_from_slice(&input[split..]),
            ];
            let (events, id, retry) = collect(chunks(parts, SseOptions::default())).await;
            assert_eq!(events, expected, "split at {split}");
            assert_eq!(id, "");
            assert_eq!(retry, Some(Duration::from_millis(150)));
        }
        let parts = input
            .iter()
            .map(|byte| Bytes::copy_from_slice(&[*byte]))
            .collect();
        assert_eq!(
            collect(chunks(parts, SseOptions::default())).await.0,
            expected
        );
    }

    #[tokio::test]
    async fn replacement_bom_and_field_rules() {
        let input = Bytes::from_static(b"data: \xff\xc3\n\nevent: unused\n\nData: ignored\nretry: 0007\nid: saved\n\ndata: \xef\xbb\xbf\n\n");
        let (events, id, retry) = collect(chunks(vec![input], SseOptions::default())).await;
        assert_eq!(events[0].data, "\u{fffd}\u{fffd}");
        assert_eq!(events[1].data, "\u{feff}");
        assert_eq!(events[1].event_type, "message");
        assert_eq!(id, "saved");
        assert_eq!(retry, Some(Duration::from_millis(7)));
    }

    #[tokio::test]
    async fn only_polls_the_body_as_needed() {
        use std::sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        };
        let polls = Arc::new(AtomicUsize::new(0));
        let count = polls.clone();
        let body = stream::iter([
            Ok(Bytes::from_static(b"data: one\n\ndata: two\n\n")),
            Ok(Bytes::from_static(b"data: three\n\n")),
        ])
        .inspect(move |_| {
            count.fetch_add(1, Ordering::SeqCst);
        });
        let mut events = chunks(Vec::new(), SseOptions::default());
        events.body = Some(Box::pin(body));
        assert_eq!(events.next().await.unwrap().unwrap().data, "one");
        assert_eq!(polls.load(Ordering::SeqCst), 1);
        assert_eq!(events.next().await.unwrap().unwrap().data, "two");
        assert_eq!(polls.load(Ordering::SeqCst), 1);
        assert_eq!(events.next().await.unwrap().unwrap().data, "three");
        assert_eq!(polls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn total_byte_limit_counts_comments() {
        let mut events = chunks(
            vec![Bytes::from_static(b": comment\n\n")],
            SseOptions::default(),
        )
        .with_byte_limit(4);
        assert!(matches!(
            events.next().await,
            Some(Err(SseError::StreamTooLarge))
        ));
        assert!(events.next().await.is_none());
    }

    #[tokio::test]
    async fn limits_terminate_stream() {
        let options = SseOptions {
            max_line_bytes: 5,
            max_event_bytes: 100,
            idle_timeout: None,
        };
        let mut stream = chunks(vec![Bytes::from_static(b"data: too long\n\n")], options);
        assert!(matches!(
            stream.next().await,
            Some(Err(SseError::LineTooLarge))
        ));
        assert!(stream.next().await.is_none());
        let options = SseOptions {
            max_line_bytes: 100,
            max_event_bytes: 4,
            idle_timeout: None,
        };
        let mut stream = chunks(vec![Bytes::from_static(b"data: ab\ndata: cd\n\n")], options);
        assert!(matches!(
            stream.next().await,
            Some(Err(SseError::EventTooLarge))
        ));
        assert!(stream.next().await.is_none());
    }
}
