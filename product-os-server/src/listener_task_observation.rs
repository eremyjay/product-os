pub use crate::server_core::listener_task_observation::*;

#[cfg(test)]
mod tests {
    #[cfg(feature = "framework-axum")]
    extern crate std as real_std;
    #[cfg(feature = "framework-axum")]
    use super::*;
    #[cfg(feature = "framework-axum")]
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    #[cfg(feature = "framework-axum")]
    use real_std::boxed::Box;
    #[cfg(feature = "framework-axum")]
    use real_std::sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    };
    #[cfg(feature = "framework-axum")]
    use real_std::time::Duration;
    #[cfg(feature = "framework-axum")]
    struct Capture(Mutex<real_std::vec::Vec<(real_std::string::String, u64)>>);
    #[cfg(feature = "framework-axum")]
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            let Some(count) =
                event
                    .fields
                    .iter()
                    .find_map(|field| match (field.key, field.value) {
                        ("active_count", FieldValue::Count(count)) => Some(count),
                        _ => None,
                    })
            else {
                return Ok(());
            };
            self.0
                .lock()
                .unwrap()
                .push((event.descriptor.code.as_str().into(), count));
            Ok(())
        }
    }
    #[cfg(feature = "framework-axum")]
    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn controlled_http_shutdown_drains_in_flight_request() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            sync::Notify,
            time::timeout,
        };

        struct BoundCapture {
            port: AtomicU64,
            ready: Notify,
            accepting: AtomicU64,
            drained: AtomicU64,
        }
        impl EventHook for BoundCapture {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                if event.descriptor.code.as_str() == "product_os.server.listener.started" {
                    let port = event
                        .fields
                        .iter()
                        .find_map(|field| match (field.key, field.value) {
                            ("bound_port", FieldValue::Count(port)) => Some(port),
                            _ => None,
                        })
                        .unwrap();
                    self.port.store(port, Ordering::Relaxed);
                    self.ready.notify_one();
                }
                if event.descriptor.code.as_str() == "product_os.server.operation.completed"
                    && event.fields.iter().any(|field| {
                        matches!(
                            (field.key, field.value),
                            ("operation", FieldValue::Code("listener_accept_loop"))
                        )
                    })
                {
                    self.accepting.fetch_add(1, Ordering::Relaxed);
                }
                if event.descriptor.code.as_str() == "product_os.server.operation.completed"
                    && event.fields.iter().any(|field| {
                        matches!(
                            (field.key, field.value),
                            ("operation", FieldValue::Code("listener_drain"))
                        )
                    })
                {
                    self.drained.fetch_add(1, Ordering::Relaxed);
                }
                Ok(())
            }
        }
        let capture: &'static BoundCapture = Box::leak(Box::new(BoundCapture {
            port: AtomicU64::new(0),
            ready: Notify::new(),
            accepting: AtomicU64::new(0),
            drained: AtomicU64::new(0),
        }));
        let started = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let handler_started = started.clone();
        let handler_release = release.clone();
        let router = axum::Router::new().route(
            "/",
            axum::routing::get(move || {
                let started = handler_started.clone();
                let release = handler_release.clone();
                async move {
                    started.notify_one();
                    release.notified().await;
                    "done"
                }
            }),
        );
        let shutdown = ServerShutdown::new(Duration::from_secs(3));
        let mut server = tokio::spawn(crate::create_http_tokio_service_with_shutdown(
            "127.0.0.1:0".parse().unwrap(),
            router,
            false,
            LogTrace::from_static(capture),
            Some(shutdown.clone()),
        ));
        timeout(Duration::from_secs(3), capture.ready.notified())
            .await
            .unwrap();
        let port = u16::try_from(capture.port.load(Ordering::Relaxed)).unwrap();
        let mut client = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        timeout(Duration::from_secs(3), started.notified())
            .await
            .unwrap();
        shutdown.request();
        assert!(timeout(Duration::from_millis(20), &mut server)
            .await
            .is_err());
        release.notify_one();
        let mut response = real_std::vec::Vec::new();
        timeout(Duration::from_secs(3), client.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert!(response.ends_with(b"done"));
        timeout(Duration::from_secs(3), server)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(capture.drained.load(Ordering::Relaxed), 1);
        assert_eq!(capture.accepting.load(Ordering::Relaxed), 1);

        let shutdown = ServerShutdown::new(Duration::from_secs(3));
        shutdown.request();
        timeout(
            Duration::from_secs(3),
            crate::create_http_tokio_service_with_shutdown(
                "127.0.0.1:0".parse().unwrap(),
                axum::Router::new(),
                false,
                LogTrace::from_static(capture),
                Some(shutdown),
            ),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(capture.accepting.load(Ordering::Relaxed), 1);
        assert_eq!(capture.drained.load(Ordering::Relaxed), 2);
    }

    #[cfg(feature = "framework-axum")]
    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn product_os_server_forwards_shutdown_to_listener() {
        use tokio::{sync::Notify, time::timeout};

        struct Ready(Notify);
        impl EventHook for Ready {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                if event.descriptor.code.as_str() == "product_os.server.listener.started" {
                    self.0.notify_one();
                }
                Ok(())
            }
        }
        let ready: &'static Ready = Box::leak(Box::new(Ready(Notify::new())));
        let shutdown = ServerShutdown::new(Duration::from_secs(3));
        let mut config = crate::ServerConfig::new();
        config.network.host = "127.0.0.1".into();
        let mut server = crate::ProductOSServer::<(), product_os_async_executor::TokioExecutor, _>::
            new_with_config(config);
        server.set_log_trace(LogTrace::from_static(ready));
        server.set_listener_shutdown(Some(shutdown.clone()));
        let listener = tokio::spawn(async move {
            server
                .create_http_server(true, false, Some(0), None, false)
                .await
        });
        timeout(Duration::from_secs(3), ready.0.notified())
            .await
            .unwrap();
        shutdown.request();
        timeout(Duration::from_secs(3), listener)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }

    #[cfg(feature = "framework-axum")]
    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn redirect_listener_starts_without_blocking_and_drains() {
        use tokio::{sync::Notify, time::timeout};

        struct Lifecycle {
            bound: Notify,
            drained: Notify,
        }
        impl EventHook for Lifecycle {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                match event.descriptor.code.as_str() {
                    "product_os.server.listener.started" => self.bound.notify_one(),
                    "product_os.server.operation.completed"
                        if event.fields.iter().any(|field| {
                            matches!(
                                (field.key, field.value),
                                ("operation", FieldValue::Code("listener_drain"))
                            )
                        }) =>
                    {
                        self.drained.notify_one()
                    }
                    _ => {}
                }
                Ok(())
            }
        }
        let lifecycle: &'static Lifecycle = Box::leak(Box::new(Lifecycle {
            bound: Notify::new(),
            drained: Notify::new(),
        }));
        let mut config = crate::ServerConfig::new();
        config.network.host = "127.0.0.1".into();
        let mut server = crate::ProductOSServer::<(), product_os_async_executor::TokioExecutor, _>::
            new_with_config(config);
        let shutdown = ServerShutdown::new(Duration::from_secs(3));
        server.set_log_trace(LogTrace::from_static(lifecycle));
        server.set_listener_shutdown(Some(shutdown.clone()));
        server
            .spawn_http_redirect("127.0.0.1:0".parse().unwrap(), axum::Router::new(), false)
            .await
            .unwrap();
        timeout(Duration::from_secs(3), lifecycle.bound.notified())
            .await
            .unwrap();
        shutdown.request();
        timeout(Duration::from_secs(3), lifecycle.drained.notified())
            .await
            .unwrap();
    }

    #[cfg(feature = "framework-axum")]
    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn controlled_http_shutdown_aborts_a_stalled_request_at_deadline() {
        use tokio::{
            io::{AsyncReadExt, AsyncWriteExt},
            sync::Notify,
            time::timeout,
        };

        struct CaptureDeadline {
            port: AtomicU64,
            ready: Notify,
            timed_out: AtomicU64,
        }
        impl EventHook for CaptureDeadline {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                if event.descriptor.code.as_str() == "product_os.server.listener.started" {
                    let port = event
                        .fields
                        .iter()
                        .find_map(|field| match (field.key, field.value) {
                            ("bound_port", FieldValue::Count(port)) => Some(port),
                            _ => None,
                        })
                        .unwrap();
                    self.port.store(port, Ordering::Relaxed);
                    self.ready.notify_one();
                }
                if event.descriptor.code.as_str() == "product_os.server.operation.failed"
                    && event.fields.iter().any(|field| {
                        matches!(
                            (field.key, field.value),
                            ("reason", FieldValue::Code("deadline_exceeded"))
                        )
                    })
                {
                    self.timed_out.fetch_add(1, Ordering::Relaxed);
                }
                Ok(())
            }
        }
        struct HandlerGuard(Arc<AtomicU64>);
        impl Drop for HandlerGuard {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::Relaxed);
            }
        }
        let capture: &'static CaptureDeadline = Box::leak(Box::new(CaptureDeadline {
            port: AtomicU64::new(0),
            ready: Notify::new(),
            timed_out: AtomicU64::new(0),
        }));
        let started = Arc::new(Notify::new());
        let dropped = Arc::new(AtomicU64::new(0));
        let handler_started = started.clone();
        let handler_dropped = dropped.clone();
        let router = axum::Router::new().route(
            "/",
            axum::routing::get(move || {
                let started = handler_started.clone();
                let dropped = handler_dropped.clone();
                async move {
                    let _guard = HandlerGuard(dropped);
                    started.notify_one();
                    core::future::pending::<&'static str>().await
                }
            }),
        );
        let shutdown = ServerShutdown::new(Duration::from_millis(30));
        let server = tokio::spawn(crate::create_http_tokio_service_with_shutdown(
            "127.0.0.1:0".parse().unwrap(),
            router,
            false,
            LogTrace::from_static(capture),
            Some(shutdown.clone()),
        ));
        timeout(Duration::from_secs(3), capture.ready.notified())
            .await
            .unwrap();
        let port = u16::try_from(capture.port.load(Ordering::Relaxed)).unwrap();
        let mut client = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        timeout(Duration::from_secs(3), started.notified())
            .await
            .unwrap();
        shutdown.request();
        let error = timeout(Duration::from_secs(3), server)
            .await
            .unwrap()
            .unwrap()
            .unwrap_err();
        assert_eq!(
            error.downcast_ref::<real_std::io::Error>().unwrap().kind(),
            real_std::io::ErrorKind::TimedOut
        );
        assert_eq!(dropped.load(Ordering::Relaxed), 1);
        assert_eq!(capture.timed_out.load(Ordering::Relaxed), 1);
        let mut response = real_std::vec::Vec::new();
        let _ = timeout(Duration::from_secs(3), client.read_to_end(&mut response))
            .await
            .unwrap();
    }

    #[cfg(feature = "framework-axum")]
    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn listener_cancellation_reports_live_connection_without_claiming_drain() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::sync::Notify;
        use tokio::time::{sleep, timeout, Duration};

        struct BoundCapture {
            tasks: Capture,
            port: AtomicU64,
            ready: Notify,
        }
        impl EventHook for BoundCapture {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                if event.descriptor.code.as_str() == "product_os.server.listener.started" {
                    let port = event
                        .fields
                        .iter()
                        .find_map(|field| match (field.key, field.value) {
                            ("bound_port", FieldValue::Count(port)) => Some(port),
                            _ => None,
                        })
                        .unwrap();
                    self.port.store(port, Ordering::Relaxed);
                    self.ready.notify_one();
                }
                self.tasks.emit(event)
            }
        }
        let capture: &'static BoundCapture = Box::leak(Box::new(BoundCapture {
            tasks: Capture(Mutex::new(real_std::vec::Vec::new())),
            port: AtomicU64::new(0),
            ready: Notify::new(),
        }));
        let started = real_std::sync::Arc::new(Notify::new());
        let release = real_std::sync::Arc::new(Notify::new());
        let handler_started = started.clone();
        let handler_release = release.clone();
        let router = axum::Router::new().route(
            "/",
            axum::routing::get(move || {
                let started = handler_started.clone();
                let release = handler_release.clone();
                async move {
                    started.notify_one();
                    release.notified().await;
                    "done"
                }
            }),
        );
        let server = tokio::spawn(crate::http_server::create_http_tokio_service(
            "127.0.0.1:0".parse().unwrap(),
            router,
            false,
            LogTrace::from_static(capture),
        ));
        timeout(Duration::from_secs(3), capture.ready.notified())
            .await
            .unwrap();
        let port = u16::try_from(capture.port.load(Ordering::Relaxed)).unwrap();
        assert_ne!(port, 0);
        let mut client = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        client
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        timeout(Duration::from_secs(3), started.notified())
            .await
            .unwrap();
        server.abort();
        assert!(server.await.unwrap_err().is_cancelled());
        assert_eq!(
            &*capture.tasks.0.lock().unwrap(),
            &[("product_os.server.listener.interrupted".into(), 1)]
        );
        release.notify_one();
        let mut response = real_std::vec::Vec::new();
        timeout(Duration::from_secs(3), client.read_to_end(&mut response))
            .await
            .unwrap()
            .unwrap();
        assert!(response.ends_with(b"done"));
        timeout(Duration::from_secs(3), async {
            loop {
                if capture.tasks.0.lock().unwrap().len() == 2 {
                    break;
                }
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(
            capture.tasks.0.lock().unwrap()[1],
            ("product_os.server.connection.task_returned".into(), 0)
        );
    }

    #[cfg(all(feature = "framework-axum", feature = "tls"))]
    #[tokio::test]
    #[ignore = "requires permission to bind a loopback TCP listener"]
    async fn invalid_tls_handshake_reports_connection_and_task_outcome() {
        use product_os_log_trace::Identifier;
        use tokio::{
            io::AsyncWriteExt,
            sync::Notify,
            time::{timeout, Duration},
        };

        struct CaptureTls {
            port: AtomicU64,
            ready: Notify,
            failed: Notify,
            returned: Notify,
            failure: Mutex<Option<(Option<Identifier>, &'static str)>>,
        }
        impl EventHook for CaptureTls {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                match event.descriptor.code.as_str() {
                    "product_os.server.listener.started" => {
                        let port = event
                            .fields
                            .iter()
                            .find_map(|field| match (field.key, field.value) {
                                ("bound_port", FieldValue::Count(port)) => Some(port),
                                _ => None,
                            })
                            .unwrap();
                        self.port.store(port, Ordering::Relaxed);
                        self.ready.notify_one();
                    }
                    "product_os.server.connection.failed" => {
                        let mut id = None;
                        let mut stage = "";
                        let mut reason = "";
                        for field in event.fields {
                            match (field.key, field.value) {
                                ("connection_id", FieldValue::Identifier(value)) => {
                                    id = Some(value)
                                }
                                ("stage", FieldValue::Code(value)) => stage = value,
                                ("reason", FieldValue::Code(value)) => reason = value,
                                _ => {}
                            }
                        }
                        if stage == "tls_handshake" {
                            *self.failure.lock().unwrap() = Some((id, reason));
                            self.failed.notify_one();
                        }
                    }
                    "product_os.server.connection.task_returned" => self.returned.notify_one(),
                    _ => {}
                }
                Ok(())
            }
        }
        let capture: &'static CaptureTls = Box::leak(Box::new(CaptureTls {
            port: AtomicU64::new(0),
            ready: Notify::new(),
            failed: Notify::new(),
            returned: Notify::new(),
            failure: Mutex::new(None),
        }));
        let server = tokio::spawn(
            crate::https_server::create_https_tokio_service_with_alpn_and_log_trace(
                "127.0.0.1:0".parse().unwrap(),
                None,
                axum::Router::new(),
                false,
                real_std::vec![b"http/1.1".to_vec()],
                LogTrace::from_static(capture),
            ),
        );
        timeout(Duration::from_secs(5), capture.ready.notified())
            .await
            .unwrap();
        let port = u16::try_from(capture.port.load(Ordering::Relaxed)).unwrap();
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        timeout(Duration::from_secs(5), capture.failed.notified())
            .await
            .unwrap();
        timeout(Duration::from_secs(5), capture.returned.notified())
            .await
            .unwrap();
        let (id, reason) = capture.failure.lock().unwrap().unwrap();
        assert!(id.is_some());
        assert!(matches!(
            reason,
            "invalid_tls_data" | "tls_handshake_error" | "peer_disconnected"
        ));
        server.abort();
        let _ = server.await;
    }
}
