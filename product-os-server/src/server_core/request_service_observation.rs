//! Observe service calls through response headers and interrupted futures.
extern crate std as real_std;
#[allow(unused_imports)]
use self::real_std::{
    borrow::ToOwned,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use core::future::Future;
use core::pin::Pin;
use core::task::{Context, Poll};
use hyper::Response;
use product_os_log_trace::{Event, EventField, Explanation, FieldValue, LogTrace};
use real_std::{boxed::Box, time::Instant};

use crate::server_core::{
    events,
    response_body_observation::{HttpContext, ObservationFields},
};

struct Observation {
    trace: LogTrace,
    context: HttpContext,
    started: Instant,
    stage: &'static str,
    active: bool,
}

impl Observation {
    fn finish(&mut self, result: &'static str, status: Option<u16>) {
        if !self.active {
            return;
        }
        self.active = false;
        let (descriptor, reason, outcome, detail) = match (result, status) {
            ("returned", Some(400..=499)) => (
                &events::REQUEST_HANDLER_REJECTED,
                "http_client_error",
                "rejected",
                "The service returned a client-error response. Inspect application or routing events for the cause. Delivery and durable effects are unconfirmed.",
            ),
            ("returned", Some(500..=599)) => (
                &events::REQUEST_HANDLER_RESPONSE_FAILED,
                "http_server_error",
                "failed",
                "The service returned a server-error response. Inspect application and dependency events for the cause. Delivery and durable effects are unconfirmed.",
            ),
            ("returned", _) => (
                &events::REQUEST_HANDLER_RETURNED,
                "response_returned",
                "completed",
                "The service returned response headers. This does not establish body delivery, client receipt or durable application effects.",
            ),
            ("failed", _) => (
                &events::REQUEST_HANDLER_FAILED,
                "service_error",
                "failed",
                "The service returned an error before response headers. Application effects may be partial. Raw errors are excluded.",
            ),
            ("panicked", _) => (
                &events::REQUEST_HANDLER_PANICKED,
                "panic_unwind",
                "unconfirmed",
                "The service call or future unwound before response headers. Application effects may be partial. Panic details are excluded.",
            ),
            _ => (
                &events::REQUEST_HANDLER_INTERRUPTED,
                "future_dropped",
                "unconfirmed",
                "The service future was dropped before response headers were observed. Cancellation or shutdown may explain this. Application effects may be partial.",
            ),
        };
        let mut fields = ObservationFields::new([
            EventField::new("method", FieldValue::Code(self.context.method)),
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(Explanation::from_reviewed(detail).unwrap()),
            ),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ]);
        if let Some(status) = status {
            fields.push(EventField::new("status", FieldValue::StatusCode(status)));
        }
        self.context.add_connection_field(&mut fields);
        crate::server_core::unwind_observation::observe_safely(|| {
            self.context.in_span(|| {
                let _ = self
                    .trace
                    .emit(&Event::new(descriptor, &fields).with_context(self.context.correlation));
            });
        });
        if result != "returned" {
            self.context.finish_span(if result == "failed" {
                "failed"
            } else {
                "interrupted"
            });
        }
    }
}

impl Drop for Observation {
    fn drop(&mut self) {
        if self.active {
            crate::server_core::unwind_observation::observe_safely(|| {
                self.finish(
                    if real_std::thread::panicking() {
                        "panicked"
                    } else {
                        "interrupted"
                    },
                    None,
                )
            });
        }
    }
}

// Records unwinding during poll even if the caller catches the panic and
// retains the future until later.
struct PollObservation<'a>(&'a mut Observation);
impl Drop for PollObservation<'_> {
    fn drop(&mut self) {
        if real_std::thread::panicking() {
            crate::server_core::unwind_observation::observe_safely(|| {
                self.0.finish("panicked", None)
            });
        }
    }
}

pub struct ObservedServiceFuture<F> {
    future: Pin<Box<F>>,
    observation: Observation,
}

impl<F, B, E> Future for ObservedServiceFuture<F>
where
    F: Future<Output = Result<Response<B>, E>>,
{
    type Output = Result<Response<B>, E>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        this.observation.stage = "response_future";
        let context = this.observation.context.clone();
        let guard = PollObservation(&mut this.observation);
        let result = context.in_span(|| this.future.as_mut().poll(cx));
        drop(guard);
        if let Poll::Ready(ref result) = result {
            match result {
                Ok(response) => {
                    this.observation.stage = "response_headers";
                    this.observation
                        .finish("returned", Some(response.status().as_u16()));
                }
                Err(_) => this.observation.finish("failed", None),
            }
        }
        result
    }
}

/// The closure is invoked synchronously so a panic in the service call is observed.
pub fn observe_service<F, B, E>(
    call: impl FnOnce() -> F,
    trace: LogTrace,
    context: HttpContext,
) -> ObservedServiceFuture<F>
where
    F: Future<Output = Result<Response<B>, E>>,
{
    let mut observation = Observation {
        trace,
        context,
        started: Instant::now(),
        stage: "service_call",
        active: true,
    };
    let future = observation.context.in_span(call);
    observation.stage = "future_not_polled";
    ObservedServiceFuture {
        future: Box::pin(future),
        observation,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, EventContext, EventHook, Identifier};
    use real_std::{
        future::{pending, ready, Future},
        prelude::v1::*,
        sync::Mutex,
        task::{Context, Poll, Waker},
    };

    #[test]
    fn panicking_hook_does_not_replace_a_service_panic() {
        struct Hook;
        impl EventHook for Hook {
            fn emit(&self, _: &Event<'_>) -> Result<(), EmitError> {
                core::panic!("private hook panic")
            }
        }
        let trace = LogTrace::from_static(Box::leak(Box::new(Hook)));
        let context = HttpContext::from_request(&hyper::Request::new(()));
        let error = real_std::panic::catch_unwind(real_std::panic::AssertUnwindSafe(|| {
            let _ = observe_service(
                || -> core::future::Ready<Result<Response<()>, ()>> {
                    core::panic!("private service panic")
                },
                trace,
                context,
            );
        }))
        .unwrap_err();
        assert_eq!(error.downcast_ref::<&str>(), Some(&"private service panic"));
    }

    #[derive(Default)]
    struct Capture(
        Mutex<
            real_std::vec::Vec<(
                EventContext,
                real_std::vec::Vec<(real_std::string::String, real_std::string::String)>,
                &'static str,
            )>,
        >,
    );

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    let value = match field.value {
                        FieldValue::Code(v) => v.into(),
                        FieldValue::Explanation(v) => v.as_str().into(),
                        FieldValue::DurationMs(v) => v.to_string(),
                        FieldValue::StatusCode(v) => v.to_string(),
                        _ => core::panic!("unexpected field"),
                    };
                    (field.key.into(), value)
                })
                .collect();
            self.0
                .lock()
                .unwrap()
                .push((event.context, fields, event.descriptor.code.as_str()));
            Ok(())
        }
    }

    #[test]
    fn service_observes_return_error_drop_and_unwind_with_request_context() {
        let capture: &'static Capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let request = hyper::Request::builder()
            .method("POST")
            .header("x-request-id", "11111111111111111111111111111111")
            .header(
                "traceparent",
                "00-22222222222222222222222222222222-3333333333333333-01",
            )
            .uri("/PRIVATE_PATH?secret=PRIVATE_TOKEN")
            .body(())
            .unwrap();
        let context = || HttpContext::from_request(&request);
        let mut cx = Context::from_waker(Waker::noop());
        let mut success = Box::pin(observe_service(
            || {
                ready(Ok::<_, ()>(
                    Response::builder().status(200).body(()).unwrap(),
                ))
            },
            trace.clone(),
            context(),
        ));
        assert!(matches!(success.as_mut().poll(&mut cx), Poll::Ready(Ok(_))));
        drop(success);
        for status in [404, 503] {
            let mut response = Box::pin(observe_service(
                || {
                    ready(Ok::<_, ()>(
                        Response::builder().status(status).body(()).unwrap(),
                    ))
                },
                trace.clone(),
                context(),
            ));
            assert!(matches!(
                response.as_mut().poll(&mut cx),
                Poll::Ready(Ok(_))
            ));
        }
        let mut failure = Box::pin(observe_service(
            || ready(Err::<Response<()>, _>("PRIVATE_ERROR")),
            trace.clone(),
            context(),
        ));
        assert!(matches!(
            failure.as_mut().poll(&mut cx),
            Poll::Ready(Err(_))
        ));
        drop(failure);
        drop(observe_service(
            || pending::<Result<Response<()>, ()>>(),
            trace.clone(),
            context(),
        ));
        let mut waiting = Box::pin(observe_service(
            || pending::<Result<Response<()>, ()>>(),
            trace.clone(),
            context(),
        ));
        assert!(waiting.as_mut().poll(&mut cx).is_pending());
        drop(waiting);
        assert!(
            real_std::panic::catch_unwind(real_std::panic::AssertUnwindSafe(|| {
                let _ = observe_service::<_, (), ()>(
                    || -> real_std::future::Ready<Result<Response<()>, ()>> {
                        core::panic!("PRIVATE_CALL")
                    },
                    trace.clone(),
                    context(),
                );
            }))
            .is_err()
        );
        let mut panicking = Box::pin(observe_service(
            || {
                real_std::future::poll_fn(|_| -> Poll<Result<Response<()>, ()>> {
                    core::panic!("PRIVATE_FUTURE")
                })
            },
            trace,
            context(),
        ));
        assert!(
            real_std::panic::catch_unwind(real_std::panic::AssertUnwindSafe(|| {
                let _ = panicking.as_mut().poll(&mut cx);
            }))
            .is_err()
        );
        drop(panicking);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 8);
        let expected_context = EventContext {
            request_id: Some(Identifier([0x11; 16])),
            trace_id: Some(Identifier([0x22; 16])),
            span_id: None,
            operation_id: None,
        };
        for (record, suffix) in records.iter().zip([
            "returned",
            "rejected",
            "response_failed",
            "failed",
            "interrupted",
            "interrupted",
            "panicked",
            "panicked",
        ]) {
            assert_eq!(record.0, expected_context);
            assert!(record.2.ends_with(suffix));
        }
        assert!(records[0].1.contains(&("status".into(), "200".into())));
        assert!(records[4]
            .1
            .contains(&("stage".into(), "future_not_polled".into())));
        assert!(records[5]
            .1
            .contains(&("stage".into(), "response_future".into())));
        assert!(records[6]
            .1
            .contains(&("stage".into(), "service_call".into())));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
}
