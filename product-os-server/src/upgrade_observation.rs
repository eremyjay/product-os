//! Observe native Flow WebSocket handshakes and handler lifetimes.
extern crate std as real_std;

use product_os_log_trace::{Event, EventContext, EventField, Explanation, FieldValue, LogTrace};
use real_std::time::Instant;

use crate::{
    events,
    response_body_observation::{HttpContext, ObservationFields},
};

/// Observe an application-owned WebSocket upgrade and its handler lifetime.
///
/// Create this at the upgrade endpoint with the request's `EventContext` and
/// optional `ConnectionId`. Clone it into Axum's `on_failed_upgrade` callback
/// and move the original into `on_upgrade`, calling [`Self::session`] with
/// the handler future. Handler return does not establish a close handshake.
#[derive(Clone)]
pub struct WebSocketUpgradeObserver {
    trace: LogTrace,
    context: HttpContext,
    started: Instant,
}

impl WebSocketUpgradeObserver {
    /// Begin observing an application-owned upgrade attempt.
    pub fn new(
        trace: LogTrace,
        correlation: EventContext,
        connection: Option<crate::ConnectionId>,
    ) -> Self {
        Self {
            trace,
            context: HttpContext::from_correlation(correlation, connection),
            started: Instant::now(),
        }
    }

    fn pending(self) -> UpgradeObservation {
        UpgradeObservation {
            trace: self.trace,
            context: self.context,
            transport: "axum",
            started: self.started,
            stage: "handshake",
            active: true,
        }
    }

    /// Report a failed handshake. The underlying error is deliberately excluded.
    pub fn failed(self) {
        self.pending().failed();
    }

    /// Observe a handler after the WebSocket stream has been established.
    pub async fn session<F: core::future::Future>(self, handler: F) -> F::Output {
        let mut observation = self.pending();
        observation.established();
        let result = handler.await;
        observation.returned();
        result
    }
}

pub(crate) struct UpgradeObservation {
    trace: LogTrace,
    context: HttpContext,
    transport: &'static str,
    started: Instant,
    stage: &'static str,
    active: bool,
}

impl UpgradeObservation {
    #[cfg(any(
        test,
        all(feature = "http3", feature = "ws"),
        all(
            feature = "framework_flow",
            feature = "executor_tokio",
            feature = "ws",
            not(feature = "flow_axum_compat")
        )
    ))]
    pub(crate) fn new(trace: LogTrace, context: HttpContext, transport: &'static str) -> Self {
        Self {
            trace,
            context,
            transport,
            started: Instant::now(),
            stage: "upgrade_prepare",
            active: true,
        }
    }

    #[cfg(any(
        test,
        all(feature = "http3", feature = "ws"),
        all(
            feature = "framework_flow",
            feature = "executor_tokio",
            feature = "ws",
            not(feature = "flow_axum_compat")
        )
    ))]
    pub(crate) fn handshake_pending(&mut self) {
        self.stage = "handshake";
    }

    pub(crate) fn established(&mut self) {
        self.emit(&events::UPGRADE_ESTABLISHED, "handshake", "established", "completed",
            "The WebSocket handshake completed and the stream was handed to the handler. The session remains active.");
        self.context.finish_span("completed");
        self.stage = "handler";
    }

    pub(crate) fn failed(&mut self) {
        self.active = false;
        self.context.finish_span("failed");
        self.emit(&events::UPGRADE_FAILED, self.stage, "upgrade_error", "failed",
            "The WebSocket upgrade or handshake failed before the handler received a stream. Raw errors are excluded.");
    }

    pub(crate) fn returned(&mut self) {
        self.active = false;
        self.emit(&events::UPGRADE_RETURNED, "handler", "handler_returned", "completed",
            "The WebSocket handler returned. This does not establish peer receipt or a completed close handshake.");
    }

    fn emit(
        &self,
        descriptor: &'static product_os_log_trace::EventDescriptor,
        stage: &'static str,
        reason: &'static str,
        outcome: &'static str,
        detail: &'static str,
    ) {
        let mut fields = ObservationFields::new([
            EventField::new("transport", FieldValue::Code(self.transport)),
            EventField::new("stage", FieldValue::Code(stage)),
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
        self.context.add_connection_field(&mut fields);
        crate::unwind_observation::emit(
            &self.trace,
            &Event::new(descriptor, &fields).with_context(self.context.correlation),
        );
    }
}

impl Drop for UpgradeObservation {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        crate::unwind_observation::observe_safely(|| {
            self.context.finish_span("interrupted");
            if real_std::thread::panicking() {
                self.emit(&events::UPGRADE_PANICKED, self.stage, "panic_unwind", "unconfirmed",
                    "The upgrade task unwound before the observed stage returned. Panic details are excluded and peer state is unconfirmed.");
            } else {
                self.emit(&events::UPGRADE_INTERRUPTED, self.stage, "task_dropped", "unconfirmed",
                    "The upgrade task was dropped before the observed stage returned. Shutdown or cancellation may explain this; peer state is unconfirmed.");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, EventContext, EventHook, Identifier};
    use real_std::{boxed::Box, prelude::v1::*, sync::Mutex, vec::Vec};

    #[derive(Default)]
    struct Capture(
        Mutex<
            Vec<(
                real_std::string::String,
                EventContext,
                real_std::string::String,
            )>,
        >,
    );

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            if !event
                .descriptor
                .code
                .as_str()
                .starts_with("product_os.server.upgrade.")
            {
                return Ok(());
            }
            let stage = event
                .fields
                .iter()
                .find_map(|field| match field.value {
                    FieldValue::Code(stage) if field.key == "stage" => Some(stage),
                    _ => None,
                })
                .unwrap();
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().into(),
                event.context,
                stage.into(),
            ));
            Ok(())
        }
    }

    #[tokio::test]
    async fn application_websocket_observer_tracks_handler_and_correlation() {
        let capture = Box::leak(Box::new(Capture::default()));
        let context = EventContext {
            request_id: Some(Identifier([1; 16])),
            trace_id: Some(Identifier([2; 16])),
        };
        let observer = WebSocketUpgradeObserver::new(
            LogTrace::from_static(capture),
            context,
            crate::ConnectionId::next(),
        );
        observer.clone().failed();
        assert_eq!(observer.clone().session(async { 42 }).await, 42);
        let mut pending = Box::pin(observer.session(core::future::pending::<()>()));
        core::future::poll_fn(|cx| {
            assert!(core::future::Future::poll(pending.as_mut(), cx).is_pending());
            core::task::Poll::Ready(())
        })
        .await;
        drop(pending);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 5);
        for (code, correlation, stage) in records.iter() {
            assert_eq!(*correlation, context);
            if code.ends_with("failed") {
                assert_eq!(stage, "handshake");
            }
        }
        assert!(records[0].0.ends_with("failed"));
        assert!(records[1].0.ends_with("established"));
        assert!(records[2].0.ends_with("returned"));
        assert!(records[3].0.ends_with("established"));
        assert!(records[4].0.ends_with("interrupted"));
        assert_eq!(records[4].2, "handler");
    }

    #[cfg(all(feature = "framework_axum", feature = "ws"))]
    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn native_axum_websocket_observes_real_handshake_and_handler() {
        let capture = Box::leak(Box::new(Capture::default()));
        let observer = WebSocketUpgradeObserver::new(
            LogTrace::from_static(capture),
            EventContext {
                request_id: Some(Identifier([1; 16])),
                trace_id: Some(Identifier([2; 16])),
            },
            crate::ConnectionId::next(),
        );
        let app = axum::Router::new().route(
            "/ws",
            axum::routing::get(move |ws: axum::extract::ws::WebSocketUpgrade| {
                let observer = observer.clone();
                async move {
                    let failed = observer.clone();
                    ws.on_failed_upgrade(move |_| failed.failed()).on_upgrade(
                        move |_socket| async move {
                            observer.session(async {}).await;
                        },
                    )
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let (_, response) =
            tokio_tungstenite::connect_async(real_std::format!("ws://{address}/ws"))
                .await
                .unwrap();
        assert_eq!(response.status().as_u16(), 101);
        tokio::time::timeout(real_std::time::Duration::from_secs(5), async {
            loop {
                if capture
                    .0
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|record| record.0.ends_with(".returned"))
                {
                    break;
                }
                tokio::time::sleep(real_std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].1.request_id, Some(Identifier([1; 16])));
        assert_eq!(records[1].1.trace_id, Some(Identifier([2; 16])));
        drop(records);
        server.abort();
    }

    #[test]
    fn upgrade_observes_handshake_handler_failure_and_interruption() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let request = hyper::Request::builder()
            .header("x-request-id", "11111111111111111111111111111111")
            .body(())
            .unwrap();
        let context =
            HttpContext::from_request(&request).with_connection(crate::ConnectionId::next());
        let observation = || UpgradeObservation::new(trace.clone(), context.clone(), "flow_http");
        let mut completed = observation();
        completed.handshake_pending();
        completed.established();
        completed.returned();
        drop(completed);
        let mut failed = observation();
        failed.handshake_pending();
        failed.failed();
        drop(failed);
        drop(observation());
        let mut handler = observation();
        handler.handshake_pending();
        handler.established();
        drop(handler);
        assert!(
            real_std::panic::catch_unwind(real_std::panic::AssertUnwindSafe(|| {
                let _observation = observation();
                core::panic!("private panic");
            }))
            .is_err()
        );
        let records = capture.0.lock().unwrap();
        let expected = [
            ("established", "handshake"),
            ("returned", "handler"),
            ("failed", "handshake"),
            ("interrupted", "upgrade_prepare"),
            ("established", "handshake"),
            ("interrupted", "handler"),
            ("panicked", "upgrade_prepare"),
        ];
        assert_eq!(records.len(), expected.len());
        for ((code, correlation, stage), (suffix, expected_stage)) in records.iter().zip(expected) {
            assert!(code.ends_with(suffix));
            assert_eq!(stage, expected_stage);
            assert_eq!(correlation.request_id, Some(Identifier([0x11; 16])));
        }
    }

    #[test]
    fn panicking_hook_does_not_replace_an_upgrade_panic() {
        struct Hook;
        impl EventHook for Hook {
            fn emit(&self, _: &Event<'_>) -> Result<(), EmitError> {
                core::panic!("private hook panic")
            }
        }
        let trace = LogTrace::from_static(Box::leak(Box::new(Hook)));
        let context = HttpContext::from_request(&hyper::Request::new(()));
        let error = real_std::panic::catch_unwind(real_std::panic::AssertUnwindSafe(|| {
            let _observation = UpgradeObservation::new(trace, context, "flow_http");
            core::panic!("private upgrade panic");
        }))
        .unwrap_err();
        assert_eq!(error.downcast_ref::<&str>(), Some(&"private upgrade panic"));
    }

    #[cfg(all(
        feature = "framework_flow",
        feature = "executor_tokio",
        feature = "ws",
        not(feature = "flow_axum_compat")
    ))]
    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn native_flow_websocket_observes_real_handshake_and_handler() {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let listener = real_std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let mut router = product_os_router::backend::ProductOSRouter::new();
        router.add_ws_handler_no_state(
            "/ws",
            |upgrade: product_os_router::shared::WebSocketUpgrade| async move {
                upgrade.on_upgrade(|_| async {})
            },
        );
        let server = tokio::spawn(crate::flow_http_server::create_flow_http_service(
            address, router, false, trace,
        ));
        let (socket, response) =
            tokio::time::timeout(real_std::time::Duration::from_secs(5), async {
                loop {
                    let mut request = real_std::format!("ws://{address}/ws")
                        .into_client_request()
                        .unwrap();
                    request.headers_mut().insert(
                        "x-request-id",
                        "11111111111111111111111111111111".parse().unwrap(),
                    );
                    request.headers_mut().insert(
                        "traceparent",
                        "00-22222222222222222222222222222222-3333333333333333-01"
                            .parse()
                            .unwrap(),
                    );
                    match tokio_tungstenite::connect_async(request).await {
                        Ok(result) => break result,
                        Err(_) => {
                            tokio::time::sleep(real_std::time::Duration::from_millis(10)).await
                        }
                    }
                }
            })
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), 101);
        tokio::time::timeout(real_std::time::Duration::from_secs(5), async {
            loop {
                if capture
                    .0
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|record| record.0.ends_with(".returned"))
                {
                    break;
                }
                tokio::time::sleep(real_std::time::Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        drop(socket);
        server.abort();
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 2);
        for (_, context, _) in records.iter() {
            assert_eq!(context.request_id, Some(Identifier([0x11; 16])));
            assert_eq!(context.trace_id, Some(Identifier([0x22; 16])));
        }
    }
}
