//! Observe request frames consumed by the handler without retaining their contents.
extern crate std as real_std;
#[allow(unused_imports)]
use self::real_std::{
    borrow::ToOwned,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use core::pin::Pin;
use core::task::{Context, Poll};
use hyper::body::{Body, Bytes, Frame, SizeHint};
use product_os_log_trace::{Event, EventField, Explanation, FieldValue, LogTrace};
#[cfg(test)]
use real_std::boxed::Box;
use real_std::time::Instant;

use crate::server_core::{
    events,
    response_body_observation::{BoxBodyError, HttpContext, ObservationFields},
};

pub fn observe_body<B: Body<Data = Bytes>>(
    body: B,
    log_trace: LogTrace,
    context: HttpContext,
) -> ObservedRequestBody<B> {
    let empty = body.is_end_stream();
    let mut observed = ObservedRequestBody {
        inner: body,
        log_trace,
        context,
        started: Instant::now(),
        bytes: 0,
        frames: 0,
        polled: false,
        active: true,
        limit_failed: false,
    };
    if empty {
        observed.finish("empty");
    }
    observed
}

/// Preserve frames and the Pathway service body error mapping when boxing the
/// observed request for the Flow router.
#[cfg(feature = "framework-flow")]
pub fn observe_flow_body<B>(
    body: B,
    log_trace: LogTrace,
    context: HttpContext,
) -> product_os_http_body::BodyBytes
where
    B: Body<Data = Bytes> + Unpin + Send + Sync + 'static,
    B::Error: core::fmt::Display + Into<BoxBodyError>,
{
    use product_os_http_body::{combinators::BoxBody, BodyError, BodyExt};
    use real_std::string::ToString;
    let observed = observe_body(body, log_trace, context)
        .map_err(|error| BodyError::Network(error.to_string()));
    product_os_http_body::BodyBytes::from(BoxBody::new(observed))
}

pub struct ObservedRequestBody<B> {
    inner: B,
    log_trace: LogTrace,
    context: HttpContext,
    started: Instant,
    bytes: u64,
    frames: u64,
    polled: bool,
    active: bool,
    limit_failed: bool,
}

impl<B> ObservedRequestBody<B> {
    fn finish(&mut self, reason: &'static str) {
        if !self.active {
            return;
        }
        self.active = false;
        let (descriptor, outcome, explanation) = match reason {
            "empty" | "complete" => (
                &events::REQUEST_BODY_COMPLETED,
                "completed",
                "The request body reached end-of-stream at the consumer boundary. Counts describe yielded frames and exclude their contents.",
            ),
            "error" | "limit_exceeded" => (
                &events::REQUEST_BODY_FAILED,
                "failed",
                "The request body returned an error after any recorded frames. The handler may have consumed a partial body. Raw errors are excluded.",
            ),
            "panic_unwind" => (
                &events::REQUEST_BODY_FAILED,
                "failed",
                "Polling the request body unwound. The handler may have consumed partial data. Panic details are excluded.",
            ),
            "not_polled" => (
                &events::REQUEST_BODY_INTERRUPTED,
                "not_consumed",
                "The request body was dropped without being polled. The handler may have intentionally ignored it.",
            ),
            _ => (
                &events::REQUEST_BODY_INTERRUPTED,
                "unconfirmed",
                "The request body was dropped before end-of-stream was observed. The handler may have consumed a partial body.",
            ),
        };
        let mut fields = ObservationFields::new([
            EventField::new("method", FieldValue::Code(self.context.method)),
            EventField::new("stage", FieldValue::Code("request_body")),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(Explanation::from_reviewed(explanation).unwrap()),
            ),
            EventField::new("byte_count", FieldValue::Count(self.bytes)),
            EventField::new("frame_count", FieldValue::Count(self.frames)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ]);
        self.context.add_connection_field(&mut fields);
        crate::server_core::unwind_observation::emit(
            &self.log_trace,
            &Event::new(descriptor, &fields).with_context(self.context.correlation),
        );
    }
}

// Observe a panic at the poll boundary even when the caller retains the body.
struct PollObservation<'a, B>(&'a mut ObservedRequestBody<B>);
impl<B> Drop for PollObservation<'_, B> {
    fn drop(&mut self) {
        if real_std::thread::panicking() {
            crate::server_core::unwind_observation::observe_safely(|| {
                self.0.finish("panic_unwind")
            });
        }
    }
}

impl<B: Body<Data = Bytes> + Unpin> Body for ObservedRequestBody<B>
where
    B::Error: Into<BoxBodyError>,
{
    type Data = Bytes;
    type Error = BoxBodyError;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        let this = self.get_mut();
        if this.limit_failed {
            return Poll::Ready(None);
        }
        this.polled = true;
        let result = {
            let guard = PollObservation(this);
            Pin::new(&mut guard.0.inner).poll_frame(cx)
        };
        match result {
            Poll::Ready(Some(Ok(frame))) => {
                if let Some(data) = frame.data_ref() {
                    if this
                        .context
                        .max_request_body_bytes
                        .is_some_and(|limit| (data.len() as u64) > limit.saturating_sub(this.bytes))
                    {
                        this.limit_failed = true;
                        this.finish("limit_exceeded");
                        return Poll::Ready(Some(Err(real_std::io::Error::new(
                            real_std::io::ErrorKind::InvalidData,
                            "request body limit exceeded",
                        )
                        .into())));
                    }
                }
                this.frames = this.frames.saturating_add(1);
                if let Some(data) = frame.data_ref() {
                    this.bytes = this.bytes.saturating_add(data.len() as u64);
                }
                if this.inner.is_end_stream() {
                    this.finish("complete");
                }
                Poll::Ready(Some(Ok(frame)))
            }
            Poll::Ready(Some(Err(error))) => {
                this.finish("error");
                Poll::Ready(Some(Err(error.into())))
            }
            Poll::Ready(None) => {
                this.finish("complete");
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.limit_failed || self.inner.is_end_stream()
    }
    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

impl<B> Drop for ObservedRequestBody<B> {
    fn drop(&mut self) {
        if self.active {
            crate::server_core::unwind_observation::observe_safely(|| {
                self.finish(if self.polled { "dropped" } else { "not_polled" });
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, EventContext, EventHook, Identifier};
    use real_std::collections::VecDeque;
    use real_std::prelude::v1::*;
    use real_std::sync::{Arc, Mutex};
    use real_std::task::{Wake, Waker};

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, EventContext, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    let value = match field.value {
                        FieldValue::Code(value) => value.into(),
                        FieldValue::Explanation(value) => value.as_str().into(),
                        FieldValue::Count(value) | FieldValue::DurationMs(value) => {
                            value.to_string()
                        }
                        _ => core::panic!("unexpected request body field"),
                    };
                    (field.key.into(), value)
                })
                .collect();
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().into(),
                event.context,
                fields,
            ));
            Ok(())
        }
    }

    struct Frames {
        frames: VecDeque<Result<Frame<Bytes>, real_std::io::Error>>,
        pending: bool,
    }
    impl Body for Frames {
        type Data = Bytes;
        type Error = real_std::io::Error;
        fn poll_frame(
            self: Pin<&mut Self>,
            _: &mut Context<'_>,
        ) -> Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
            let this = self.get_mut();
            if this.pending {
                Poll::Pending
            } else {
                Poll::Ready(this.frames.pop_front())
            }
        }
    }

    struct Noop;
    impl Wake for Noop {
        fn wake(self: Arc<Self>) {}
    }

    fn context() -> HttpContext {
        let request = hyper::Request::builder()
            .method("POST")
            .header("x-request-id", "00112233-4455-6677-8899-aabbccddeeff")
            .body(())
            .unwrap();
        HttpContext::from_request(&request)
    }

    #[test]
    fn streamed_request_limit_rejects_the_first_excess_frame() {
        let mut context = context();
        context.max_request_body_bytes = Some(4);
        let mut body = Box::pin(observe_body(
            Frames {
                frames: [
                    Ok(Frame::data(Bytes::from_static(b"ab"))),
                    Ok(Frame::data(Bytes::from_static(b"cde"))),
                ]
                .into_iter()
                .collect(),
                pending: false,
            },
            LogTrace::noop(),
            context,
        ));
        let waker = Waker::from(Arc::new(Noop));
        let mut cx = Context::from_waker(&waker);
        assert!(matches!(
            body.as_mut().poll_frame(&mut cx),
            Poll::Ready(Some(Ok(_)))
        ));
        assert!(matches!(
            body.as_mut().poll_frame(&mut cx),
            Poll::Ready(Some(Err(_)))
        ));
        assert!(matches!(
            body.as_mut().poll_frame(&mut cx),
            Poll::Ready(None)
        ));
    }

    #[test]
    fn request_frames_report_completion_failure_and_early_drop_once() {
        let capture: &'static Capture = Box::leak(Box::new(Capture::default()));
        let log = LogTrace::from_static(capture);
        let waker = Waker::from(Arc::new(Noop));
        let mut cx = Context::from_waker(&waker);
        let data = || Ok(Frame::data(Bytes::from_static(b"private")));
        let mut complete = Box::pin(observe_body(
            Frames {
                frames: [data(), data()].into_iter().collect(),
                pending: false,
            },
            log.clone(),
            context(),
        ));
        assert!(matches!(
            complete.as_mut().poll_frame(&mut cx),
            Poll::Ready(Some(Ok(_)))
        ));
        assert!(matches!(
            complete.as_mut().poll_frame(&mut cx),
            Poll::Ready(Some(Ok(_)))
        ));
        assert!(matches!(
            complete.as_mut().poll_frame(&mut cx),
            Poll::Ready(None)
        ));
        drop(complete);

        let mut failed = Box::pin(observe_body(
            Frames {
                frames: [data(), Err(real_std::io::Error::other("private failure"))]
                    .into_iter()
                    .collect(),
                pending: false,
            },
            log.clone(),
            context(),
        ));
        assert!(matches!(
            failed.as_mut().poll_frame(&mut cx),
            Poll::Ready(Some(Ok(_)))
        ));
        assert!(matches!(
            failed.as_mut().poll_frame(&mut cx),
            Poll::Ready(Some(Err(_)))
        ));
        drop(failed);

        drop(observe_body(
            Frames {
                frames: VecDeque::new(),
                pending: true,
            },
            log.clone(),
            context(),
        ));
        let mut pending = Box::pin(observe_body(
            Frames {
                frames: VecDeque::new(),
                pending: true,
            },
            log,
            context(),
        ));
        assert!(matches!(
            pending.as_mut().poll_frame(&mut cx),
            Poll::Pending
        ));
        drop(pending);

        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 4);
        assert_eq!(records[0].0, "product_os.server.request_body.completed");
        assert_eq!(records[1].0, "product_os.server.request_body.failed");
        assert_eq!(records[2].0, "product_os.server.request_body.interrupted");
        assert_eq!(records[3].0, "product_os.server.request_body.interrupted");
        assert_eq!(
            records[0].1.request_id,
            Some(Identifier([
                0, 17, 34, 51, 68, 85, 102, 119, 136, 153, 170, 187, 204, 221, 238, 255
            ]))
        );
        let field = |index: usize, key: &str| {
            records[index]
                .2
                .iter()
                .find(|(name, _)| name == key)
                .unwrap()
                .1
                .as_str()
        };
        assert_eq!(field(0, "byte_count"), "14");
        assert_eq!(field(1, "byte_count"), "7");
        assert_eq!(field(2, "reason"), "not_polled");
        assert_eq!(field(3, "reason"), "dropped");
        assert!(!format!("{records:?}").contains("private"));
    }
    #[cfg(feature = "framework-flow")]
    #[test]
    fn pathway_flow_boxing_preserves_frames_and_errors() {
        let capture: &'static Capture = Box::leak(Box::new(Capture::default()));
        let log = LogTrace::from_static(capture);
        let waker = Waker::from(Arc::new(Noop));
        let mut cx = Context::from_waker(&waker);
        let mut trailers = hyper::HeaderMap::new();
        trailers.insert("x-test", hyper::header::HeaderValue::from_static("private"));
        let mut body = Box::pin(observe_flow_body(
            Frames {
                frames: [
                    Ok(Frame::data(Bytes::from_static(b"private"))),
                    Ok(Frame::trailers(trailers)),
                    Err(real_std::io::Error::other("private failure")),
                ]
                .into_iter()
                .collect(),
                pending: false,
            },
            log,
            context(),
        ));
        let Poll::Ready(Some(Ok(data))) = body.as_mut().poll_frame(&mut cx) else {
            core::panic!("missing data")
        };
        assert_eq!(data.data_ref().unwrap().as_ref(), b"private");
        let Poll::Ready(Some(Ok(trailers))) = body.as_mut().poll_frame(&mut cx) else {
            core::panic!("missing trailers")
        };
        assert!(trailers.trailers_ref().is_some());
        assert!(matches!(
            body.as_mut().poll_frame(&mut cx),
            Poll::Ready(Some(Err(product_os_http_body::BodyError::Network(_))))
        ));
        drop(body);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, "product_os.server.request_body.failed");
        assert!(!format!("{records:?}").contains("private"));
    }
}
