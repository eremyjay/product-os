pub use crate::server_core::response_body_observation::*;

#[cfg(test)]
mod tests {
    extern crate std as real_std;
    #[cfg(all(feature = "tower-compression", feature = "distributed-tracing"))]
    use core::pin::Pin;
    #[cfg(all(feature = "tower-compression", feature = "distributed-tracing"))]
    use core::task::{Context, Poll};
    #[cfg(all(feature = "tower-compression", feature = "distributed-tracing"))]
    use hyper::body::{Body, Bytes};
    use product_os_log_trace::{Event, EventContext, FieldValue, LogTrace};

    #[cfg(all(feature = "tower-compression", feature = "distributed-tracing"))]
    use super::*;
    #[cfg(all(feature = "tower-compression", feature = "distributed-tracing"))]
    use http_body_util::BodyExt as _;
    #[cfg(feature = "framework-axum")]
    use product_os_log_trace::Identifier;
    use product_os_log_trace::{EmitError, EventHook};
    use real_std::sync::{Arc, Mutex};
    use std::prelude::v1::*;

    #[derive(Default)]
    struct Capture(
        Mutex<
            real_std::vec::Vec<(
                real_std::string::String,
                EventContext,
                real_std::vec::Vec<(real_std::string::String, real_std::string::String)>,
            )>,
        >,
    );
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let code = event.descriptor.code.as_str();
            if !code.starts_with("product_os.server.response_body.")
                && !code.starts_with("product_os.server.request_handler.")
                && !code.starts_with("product_os.server.request_body.")
            {
                return Ok(());
            }
            let fields = event
                .fields
                .iter()
                .map(|field| {
                    let value = match field.value {
                        FieldValue::Code(v) => v.into(),
                        FieldValue::Explanation(v) => v.as_str().into(),
                        FieldValue::Count(v) | FieldValue::DurationMs(v) => v.to_string(),
                        FieldValue::StatusCode(v) => v.to_string(),
                        FieldValue::Identifier(v) => real_std::format!("{v:?}"),
                        _ => core::panic!("unexpected body field"),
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

    #[cfg(all(feature = "tower-compression", feature = "distributed-tracing"))]
    async fn exercise_compressed_streamed_upload<S, B>(service: S)
    where
        S: tower::Service<
                hyper::Request<product_os_router::shared::Body>,
                Response = hyper::Response<B>,
                Error = core::convert::Infallible,
            > + Send,
        S::Future: Send,
        B: Body<Data = Bytes> + Send + 'static,
        B::Error: Into<BoxBodyError> + Send + Sync + 'static,
    {
        use product_os_router::shared;
        use real_std::io::Read as _;
        use tower::ServiceExt as _;

        const TOTAL: usize = 12 * 1024 * 1024;
        const CHUNK: usize = 4 * 1024 * 1024;
        let expected = Bytes::from(real_std::vec![b'x'; TOTAL]);
        let chunks = (0..TOTAL)
            .step_by(CHUNK)
            .map(|start| Ok::<_, real_std::io::Error>(expected.slice(start..start + CHUNK)))
            .collect::<real_std::vec::Vec<_>>();
        let request = hyper::Request::builder()
            .method("POST")
            .uri("/upload")
            .header("accept-encoding", "gzip")
            .body(shared::Body::new_stream(futures::stream::iter(chunks)))
            .unwrap();
        let response = service.oneshot(request).await.unwrap();
        assert_eq!(response.status(), hyper::StatusCode::OK);
        assert_eq!(response.headers()["content-encoding"], "gzip");

        let capture: &'static Capture = Box::leak(Box::new(Capture::default()));
        let context_request = hyper::Request::builder()
            .method("POST")
            .header("x-request-id", "11111111111111111111111111111111")
            .header(
                "traceparent",
                "00-22222222222222222222222222222222-3333333333333333-01",
            )
            .body(())
            .unwrap();
        let mut observed = observe_response(
            response,
            LogTrace::from_static(capture),
            HttpContext::from_request(&context_request),
        )
        .into_body();
        let mut compressed = real_std::vec::Vec::new();
        while let Some(frame) = http_body_util::BodyExt::frame(&mut observed).await {
            let frame = frame.expect("compressed response should stream without errors");
            if let Some(bytes) = frame.data_ref() {
                compressed.extend_from_slice(bytes);
            }
        }
        assert!(compressed.len() < expected.len());
        let mut decoded = real_std::vec::Vec::new();
        flate2::read::GzDecoder::new(compressed.as_slice())
            .read_to_end(&mut decoded)
            .unwrap();
        assert_eq!(decoded.as_slice(), expected.as_ref());

        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, "product_os.server.response_body.completed");
        assert!(records[0].2.iter().any(|(key, value)| {
            key == "byte_count" && value.parse::<u64>().is_ok_and(|count| count > 0)
        }));
    }

    #[cfg(all(
        feature = "framework-flow",
        feature = "tower-compression",
        feature = "distributed-tracing"
    ))]
    #[tokio::test]
    async fn compressed_slow_reader_disconnect_is_observed_and_cancels_source() {
        use futures::Stream;
        use product_os_router::{TowerCompressionConfig, TowerCompressionLayer};
        use product_os_router::Body as FlowBody;
        use real_std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use tower::{Layer, ServiceExt};

        struct Source {
            emitted: bool,
            polls: Arc<AtomicUsize>,
            dropped: Arc<AtomicBool>,
        }
        impl Stream for Source {
            type Item = Result<Bytes, real_std::io::Error>;

            fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
                let this = self.get_mut();
                this.polls.fetch_add(1, Ordering::SeqCst);
                if this.emitted {
                    Poll::Pending
                } else {
                    this.emitted = true;
                    Poll::Ready(Some(Ok(Bytes::from(real_std::vec![b'x'; 64 * 1024]))))
                }
            }
        }
        impl Drop for Source {
            fn drop(&mut self) {
                self.dropped.store(true, Ordering::SeqCst);
            }
        }

        let capture: &'static Capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let polls = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicBool::new(false));
        let source_polls = polls.clone();
        let source_dropped = dropped.clone();
        let service = tower::service_fn(move |_: hyper::Request<FlowBody>| {
            let source = Source {
                emitted: false,
                polls: source_polls.clone(),
                dropped: source_dropped.clone(),
            };
            async move {
                Ok::<_, core::convert::Infallible>(hyper::Response::new(FlowBody::new_stream(
                    source,
                )))
            }
        });
        let service = TowerCompressionLayer::new(TowerCompressionConfig::default()).layer(service);
        let request = hyper::Request::builder()
            .header("accept-encoding", "gzip")
            .body(FlowBody::empty())
            .unwrap();
        let response = service.oneshot(request).await.unwrap();
        assert_eq!(response.headers()["content-encoding"], "gzip");

        let context_request = hyper::Request::builder()
            .method("GET")
            .header("x-request-id", "11111111111111111111111111111111")
            .body(())
            .unwrap();
        let mut observed =
            observe_response(response, trace, HttpContext::from_request(&context_request))
                .into_body();
        let first_frame = real_std::time::Duration::from_secs(2);
        let frame =
            tokio::time::timeout(first_frame, http_body_util::BodyExt::frame(&mut observed))
                .await
                .expect("compressed body should yield data")
                .expect("compressed stream should remain open while the source is pending")
                .expect("compressed source should not error");
        assert!(frame.data_ref().is_some());

        let polls_while_reading = polls.load(Ordering::SeqCst);
        tokio::time::sleep(real_std::time::Duration::from_millis(20)).await;
        assert_eq!(polls.load(Ordering::SeqCst), polls_while_reading);

        drop(observed);
        assert!(dropped.load(Ordering::SeqCst));
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, "product_os.server.response_body.interrupted");
        assert!(records[0].2.iter().any(|(key, value)| {
            key == "frame_count" && value.parse::<u64>().is_ok_and(|count| count > 0)
        }));
        assert!(records[0].2.iter().any(|(key, value)| {
            key == "byte_count" && value.parse::<u64>().is_ok_and(|count| count > 0)
        }));
    }

    #[cfg(all(
        feature = "framework-flow",
        feature = "tower-compression",
        feature = "distributed-tracing"
    ))]
    #[tokio::test]
    async fn flow_compression_traces_large_download_and_streamed_upload() {
        use product_os_router::{TowerCompressionConfig, TowerCompressionLayer};
        use product_os_router::shared;
        use tower::Layer;

        let service = tower::service_fn(|request: hyper::Request<shared::Body>| async move {
            let uploaded = request.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(uploaded.len(), 12 * 1024 * 1024);
            assert!(uploaded.iter().all(|byte| *byte == b'x'));
            Ok::<_, core::convert::Infallible>(
                hyper::Response::builder()
                    .header("content-type", "text/plain")
                    .body(shared::Body::from(uploaded))
                    .unwrap(),
            )
        });
        let service = TowerCompressionLayer::new(TowerCompressionConfig {
            min_size: 0,
            gzip: true,
            brotli: false,
            zstd: false,
            deflate: false,
        })
        .layer(service);
        exercise_compressed_streamed_upload(service).await;
    }

    #[cfg(all(
        feature = "framework-axum",
        feature = "tower-compression",
        feature = "distributed-tracing"
    ))]
    #[tokio::test]
    async fn axum_compression_traces_large_download_and_streamed_upload() {
        use product_os_router::shared;
        use tower::Layer;

        let service = tower::service_fn(|request: hyper::Request<shared::Body>| async move {
            let uploaded = request.into_body().collect().await.unwrap().to_bytes();
            assert_eq!(uploaded.len(), 12 * 1024 * 1024);
            assert!(uploaded.iter().all(|byte| *byte == b'x'));
            Ok::<_, core::convert::Infallible>(
                hyper::Response::builder()
                    .header("content-type", "text/plain")
                    .body(shared::Body::from(uploaded))
                    .unwrap(),
            )
        });
        let service = tower_http::compression::CompressionLayer::new()
            .gzip(true)
            .br(false)
            .deflate(false)
            .zstd(false)
            .layer(service);
        exercise_compressed_streamed_upload(service).await;
    }

    #[cfg(all(
        feature = "framework-axum",
        feature = "tower-compression",
        feature = "distributed-tracing"
    ))]
    #[tokio::test]
    async fn axum_compressed_slow_reader_disconnect_is_observed_and_cancels_source() {
        use axum::body::Body as AxumBody;
        use futures::Stream;
        use real_std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use tower::{Layer, ServiceExt};

        struct Source {
            emitted: bool,
            polls: Arc<AtomicUsize>,
            dropped: Arc<AtomicBool>,
        }
        impl Stream for Source {
            type Item = Result<Bytes, real_std::io::Error>;

            fn poll_next(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
                let this = self.get_mut();
                this.polls.fetch_add(1, Ordering::SeqCst);
                if this.emitted {
                    Poll::Pending
                } else {
                    this.emitted = true;
                    Poll::Ready(Some(Ok(Bytes::from(real_std::vec![b'x'; 64 * 1024]))))
                }
            }
        }
        impl Drop for Source {
            fn drop(&mut self) {
                self.dropped.store(true, Ordering::SeqCst);
            }
        }

        let capture: &'static Capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let polls = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicBool::new(false));
        let source_polls = polls.clone();
        let source_dropped = dropped.clone();
        let service = tower::service_fn(move |_: hyper::Request<AxumBody>| {
            let source = Source {
                emitted: false,
                polls: source_polls.clone(),
                dropped: source_dropped.clone(),
            };
            async move {
                let response = hyper::Response::builder()
                    .header("content-type", "text/plain")
                    .body(AxumBody::from_stream(source))
                    .unwrap();
                Ok::<_, core::convert::Infallible>(response)
            }
        });
        let service = tower_http::compression::CompressionLayer::new()
            .gzip(true)
            .br(false)
            .deflate(false)
            .zstd(false)
            .layer(service);
        let request = hyper::Request::builder()
            .header("accept-encoding", "gzip")
            .body(AxumBody::empty())
            .unwrap();
        let response = service.oneshot(request).await.unwrap();
        assert_eq!(response.headers()["content-encoding"], "gzip");

        let context_request = hyper::Request::builder()
            .method("GET")
            .header("x-request-id", "11111111111111111111111111111111")
            .body(())
            .unwrap();
        let mut observed =
            observe_response(response, trace, HttpContext::from_request(&context_request))
                .into_body();
        let frame = tokio::time::timeout(
            real_std::time::Duration::from_secs(2),
            http_body_util::BodyExt::frame(&mut observed),
        )
        .await
        .expect("compressed body should yield data")
        .expect("compressed stream should remain open while the source is pending")
        .expect("compressed source should not error");
        assert!(frame.data_ref().is_some());

        let polls_while_reading = polls.load(Ordering::SeqCst);
        tokio::time::sleep(real_std::time::Duration::from_millis(20)).await;
        assert_eq!(polls.load(Ordering::SeqCst), polls_while_reading);

        drop(observed);
        assert!(dropped.load(Ordering::SeqCst));
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].0, "product_os.server.response_body.interrupted");
        assert!(records[0].2.iter().any(|(key, value)| {
            key == "frame_count" && value.parse::<u64>().is_ok_and(|count| count > 0)
        }));
        assert!(records[0].2.iter().any(|(key, value)| {
            key == "byte_count" && value.parse::<u64>().is_ok_and(|count| count > 0)
        }));
    }

    #[cfg(feature = "framework-axum")]
    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn http_server_emits_body_observation_for_a_real_response() {
        let listener = real_std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let ids = Arc::new(Mutex::new(real_std::vec::Vec::new()));
        let handler_ids = ids.clone();
        let router = axum::Router::new().route(
            "/",
            axum::routing::get(
                move |axum::extract::Extension(context): axum::extract::Extension<EventContext>,
                      axum::extract::Extension(connection): axum::extract::Extension<
                    crate::ConnectionId,
                >| {
                    let handler_ids = handler_ids.clone();
                    async move {
                        assert!(context.request_id.is_some() && context.trace_id.is_some());
                        handler_ids.lock().unwrap().push(connection.identifier());
                        "response"
                    }
                },
            ),
        );
        let server = tokio::spawn(crate::http_server::create_http_tokio_service(
            address, router, false, trace,
        ));
        let response = tokio::task::spawn_blocking(move || {
            use real_std::io::{Read, Write};
            let mut stream = (0..100).find_map(|_| {
                let connection = real_std::net::TcpStream::connect(address).ok();
                if connection.is_none() { real_std::thread::sleep(real_std::time::Duration::from_millis(10)); }
                connection
            }).expect("local server did not start");
            stream.set_read_timeout(Some(real_std::time::Duration::from_secs(3))).unwrap();
            stream.write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nx-request-id: 11111111111111111111111111111111\r\ntraceparent: 00-22222222222222222222222222222222-3333333333333333-01\r\n\r\nGET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nx-request-id: 44444444444444444444444444444444\r\ntraceparent: 00-55555555555555555555555555555555-6666666666666666-01\r\n\r\n").unwrap();
            let mut response = real_std::string::String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        }).await.unwrap();
        server.abort();
        assert_eq!(response.matches("response").count(), 2);
        let ids = ids.lock().unwrap();
        assert_eq!(ids.len(), 2);
        assert_eq!(ids[0], ids[1]);
        let connection = real_std::format!("{:?}", ids[0]);
        let records = capture.0.lock().unwrap();
        assert!(records.iter().all(|record| {
            record
                .2
                .contains(&("connection_id".into(), connection.clone()))
        }));
        let event = records
            .iter()
            .find(|record| record.0 == "product_os.server.response_body.completed")
            .unwrap();
        assert_eq!(event.1.request_id, Some(Identifier([0x11; 16])));
        assert!(event.2.contains(&("byte_count".into(), "8".into())));
        let handler = records
            .iter()
            .find(|record| record.0 == "product_os.server.request_handler.returned")
            .unwrap();
        assert_eq!(handler.1, event.1);
        assert_eq!(handler.1.trace_id, Some(Identifier([0x22; 16])));
        assert!(handler.2.contains(&("status".into(), "200".into())));
        assert!(records.iter().any(|record| record.0
            == "product_os.server.request_handler.returned"
            && record.1.request_id == Some(Identifier([0x44; 16]))
            && record.1.trace_id == Some(Identifier([0x55; 16]))));
    }
}
