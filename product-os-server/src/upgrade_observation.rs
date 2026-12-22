#[cfg(test)]
use crate::server_core::response_body_observation::HttpContext;
pub use crate::server_core::upgrade_observation::*;
#[cfg(all(test, feature = "framework_axum", feature = "ws"))]
use product_os_log_trace::EventContext;
#[cfg(test)]
use product_os_log_trace::{Event, FieldValue, LogTrace};
#[cfg(test)]
extern crate std as real_std;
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
            span_id: None,
            operation_id: None,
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
                span_id: None,
                operation_id: None,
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

    #[cfg(all(feature = "framework_flow", feature = "executor_tokio", feature = "ws"))]
    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn native_flow_websocket_observes_real_handshake_and_handler() {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let listener = real_std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let mut router = product_os_flow::Router::new();
        router.add_get(
            "/ws",
            |upgrade: product_os_flow::WebSocketUpgrade| async move {
                upgrade.on_upgrade(|_| async {})
            },
        );
        let server = tokio::spawn(product_os_server::create_flow_http_service_with_shutdown(
            address, router, false, trace, None,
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
