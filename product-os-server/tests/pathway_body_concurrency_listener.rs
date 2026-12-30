#![cfg(all(
    feature = "pathway-http-body",
    feature = "framework-flow",
    not(feature = "framework-axum"),
    feature = "core",
    feature = "executor_tokio"
))]

use product_os_async_executor::TokioExecutor;
use product_os_flow::{Body, Request, Response, StatusCode};
use product_os_router::pathway::{
    map_response, recover, service_fn, AdmissionPolicy, BodyConcurrencyWrapper, ConcurrencyLimit,
    ExecutionError, PermitBody, RequestContext, WrapperStack,
};
use product_os_server::backend::{ProductOSServer, ServerConfig};
use std::{
    convert::Infallible,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct DropNotice {
    limit: ConcurrencyLimit,
    dropped: Arc<tokio::sync::Notify>,
}
impl Drop for DropNotice {
    fn drop(&mut self) {
        assert_eq!(
            self.limit.available(),
            0,
            "producer must drop before permit"
        );
        self.dropped.notify_one();
    }
}

async fn get(port: u16, path: &str) -> String {
    let mut client = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    client
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let mut response = String::new();
    client.read_to_string(&mut response).await.unwrap();
    response
}

async fn run_case(body_timeout: bool) {
    tokio::time::timeout(Duration::from_secs(15), async {
        let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = reserved.local_addr().unwrap().port();
        drop(reserved);
        let mut config = ServerConfig::new();
        config.network.host = "127.0.0.1".into();
        config.network.port = port;
        config.network.secure = false;
        config.network.protocol = "http".into();
        if body_timeout {
            config.http3.max_response_body_secs = Some(1);
        }
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
            ProductOSServer::new_with_config(config);
        let limit = ConcurrencyLimit::new(1, 0).unwrap();
        let dropped = Arc::new(tokio::sync::Notify::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let service = service_fn({
            let limit = limit.clone();
            let dropped = dropped.clone();
            let calls = calls.clone();
            move |_: Request<Body>| {
                calls.fetch_add(1, Ordering::SeqCst);
                let guard = DropNotice {
                    limit: limit.clone(),
                    dropped: dropped.clone(),
                };
                async move {
                    let stream = futures::stream::unfold((0, guard), |(state, guard)| async move {
                        if state == 0 {
                            Some((
                                Ok::<_, std::io::Error>(product_os_flow::Bytes::from_static(
                                    b"first",
                                )),
                                (1, guard),
                            ))
                        } else {
                            std::future::pending().await
                        }
                    });
                    Ok::<_, Infallible>(Response::new(Body::from_stream(stream)))
                }
            }
        });
        server
            .get_router()
            .add_pathway_service("/stream", service, |_: &Request<Body>| {
                RequestContext::new()
            });
        server.get_router().add_get("/fast", || async { "ok" });
        let wrapper = WrapperStack::new(
            recover(|error: ExecutionError<Infallible>| match error {
                ExecutionError::Inner(never) => match never {},
                _ => Response::builder()
                    .status(StatusCode::SERVICE_UNAVAILABLE)
                    .body(Body::empty())
                    .unwrap(),
            }),
            WrapperStack::new(
                map_response(|response: Response<PermitBody<Body>>| response.map(Body::from_body)),
                BodyConcurrencyWrapper::new(limit.clone(), 1, AdmissionPolicy::Reject),
            ),
        );
        server
            .get_router()
            .add_pathway_wrapper(wrapper, |_: &Request<Body>| RequestContext::new());
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let mut first = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        first
            .write_all(b"GET /stream HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut received = Vec::new();
        while !received.windows(5).any(|bytes| bytes == b"first") {
            let mut buffer = [0; 1024];
            let count = first.read(&mut buffer).await.unwrap();
            assert_ne!(count, 0);
            received.extend_from_slice(&buffer[..count]);
        }
        assert_eq!(limit.available(), 0);
        let rejected = get(port, "/fast").await;
        assert!(rejected.starts_with("HTTP/1.1 503"), "{rejected}");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        if !body_timeout {
            drop(first);
        }
        tokio::time::timeout(Duration::from_secs(4), dropped.notified())
            .await
            .expect("stream producer should drop");
        tokio::time::timeout(Duration::from_secs(4), async {
            while limit.available() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("permit should be returned");
        let response = get(port, "/fast").await;
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(response.ends_with("ok"));
        shutdown.request();
    })
    .await
    .expect("body concurrency listener timed out");
}

#[tokio::test]
async fn disconnect_releases_body_scoped_admission() {
    run_case(false).await;
}

#[tokio::test]
async fn response_timeout_releases_body_scoped_admission() {
    run_case(true).await;
}

#[tokio::test]
async fn http2_stream_reset_returns_capacity_on_same_connection() {
    use http_body_util::{BodyExt, Empty};
    use product_os_flow::Bytes;

    tokio::time::timeout(Duration::from_secs(15), async {
        let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = reserved.local_addr().unwrap().port();
        drop(reserved);
        let mut config = ServerConfig::new();
        config.network.host = "127.0.0.1".into();
        config.network.port = port;
        config.network.secure = false;
        config.network.protocol = "http".into();
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
            ProductOSServer::new_with_config(config);
        let limit = ConcurrencyLimit::new(1, 0).unwrap();
        let dropped = Arc::new(tokio::sync::Notify::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let service = service_fn({
            let limit = limit.clone();
            let dropped = dropped.clone();
            let calls = calls.clone();
            move |_: Request<Body>| {
                calls.fetch_add(1, Ordering::SeqCst);
                let guard = DropNotice {
                    limit: limit.clone(),
                    dropped: dropped.clone(),
                };
                async move {
                    let stream = futures::stream::unfold((0, guard), |(state, guard)| async move {
                        if state == 0 {
                            Some((
                                Ok::<_, std::io::Error>(Bytes::from_static(b"first")),
                                (1, guard),
                            ))
                        } else {
                            std::future::pending().await
                        }
                    });
                    Ok::<_, Infallible>(Response::new(Body::from_stream(stream)))
                }
            }
        });
        server
            .get_router()
            .add_pathway_service("/stream", service, |_: &Request<Body>| {
                RequestContext::new()
            });
        server.get_router().add_get("/fast", || async { "ok" });
        let wrapper = WrapperStack::new(
            recover(|error: ExecutionError<Infallible>| match error {
                ExecutionError::Inner(never) => match never {},
                _ => Response::builder()
                    .status(StatusCode::SERVICE_UNAVAILABLE)
                    .body(Body::empty())
                    .unwrap(),
            }),
            WrapperStack::new(
                map_response(|response: Response<PermitBody<Body>>| response.map(Body::from_body)),
                BodyConcurrencyWrapper::new(limit.clone(), 1, AdmissionPolicy::Reject),
            ),
        );
        server
            .get_router()
            .add_pathway_wrapper(wrapper, |_: &Request<Body>| RequestContext::new());
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let (mut sender, connection) = hyper::client::conn::http2::handshake(
            hyper_util::rt::TokioExecutor::new(),
            hyper_util::rt::TokioIo::new(socket),
        )
        .await
        .unwrap();
        let connection = tokio::spawn(async move { connection.await });
        let request = |path| {
            hyper::Request::builder()
                .uri(path)
                .body(Empty::<Bytes>::new())
                .unwrap()
        };
        let mut stream = sender.send_request(request("/stream")).await.unwrap();
        assert_eq!(stream.status(), StatusCode::OK);
        assert_eq!(stream.version(), hyper::Version::HTTP_2);
        assert_eq!(
            stream
                .body_mut()
                .frame()
                .await
                .unwrap()
                .unwrap()
                .into_data()
                .unwrap(),
            Bytes::from_static(b"first")
        );
        assert_eq!(limit.available(), 0);
        let rejected = sender.send_request(request("/fast")).await.unwrap();
        assert_eq!(rejected.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        drop(stream);
        tokio::time::timeout(Duration::from_secs(4), dropped.notified())
            .await
            .expect("stream reset must drop producer");
        tokio::time::timeout(Duration::from_secs(4), async {
            while limit.available() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("stream reset must release permit");
        let response = sender.send_request(request("/fast")).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.version(), hyper::Version::HTTP_2);
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            Bytes::from_static(b"ok")
        );
        drop(sender);
        connection.abort();
        shutdown.request();
    })
    .await
    .expect("HTTP/2 body concurrency test timed out");
}

#[cfg(feature = "compression")]
#[tokio::test]
async fn body_scope_wraps_compressed_http2_response_until_reset() {
    use http_body_util::{BodyExt, Empty};
    use product_os_flow::Bytes;
    use std::io::Read;

    tokio::time::timeout(Duration::from_secs(15), async {
        let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = reserved.local_addr().unwrap().port();
        drop(reserved);
        let mut config = ServerConfig::new();
        config.network.host = "127.0.0.1".into();
        config.network.port = port;
        config.network.secure = false;
        config.network.protocol = "http".into();
        config.compression = Some(product_os_server::Compression {
            enable: true,
            gzip: true,
            deflate: false,
            brotli: false,
        });
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
            ProductOSServer::new_with_config(config);
        let limit = ConcurrencyLimit::new(1, 0).unwrap();
        let dropped = Arc::new(tokio::sync::Notify::new());
        let service = service_fn({
            let limit = limit.clone();
            let dropped = dropped.clone();
            move |_: Request<Body>| {
                let guard = DropNotice {
                    limit: limit.clone(),
                    dropped: dropped.clone(),
                };
                async move {
                    let stream =
                        futures::stream::unfold((false, guard), |(sent, guard)| async move {
                            if sent {
                                std::future::pending().await
                            } else {
                                let mut state = 0x7ab3_5c91u32;
                                let data: Vec<u8> = (0..65536)
                                    .map(|_| {
                                        state ^= state << 13;
                                        state ^= state >> 17;
                                        state ^= state << 5;
                                        state as u8
                                    })
                                    .collect();
                                Some((Ok::<_, std::io::Error>(Bytes::from(data)), (true, guard)))
                            }
                        });
                    Ok::<_, Infallible>(Response::new(Body::from_stream(stream)))
                }
            }
        });
        server
            .get_router()
            .add_pathway_service("/stream", service, |_: &Request<Body>| {
                RequestContext::new()
            });
        server
            .get_router()
            .add_get("/fast", || async { "x".repeat(4096) });
        let wrapper = WrapperStack::new(
            recover(|error: ExecutionError<Infallible>| match error {
                ExecutionError::Inner(never) => match never {},
                _ => Response::builder()
                    .status(StatusCode::SERVICE_UNAVAILABLE)
                    .body(Body::empty())
                    .unwrap(),
            }),
            WrapperStack::new(
                map_response(|response: Response<PermitBody<Body>>| response.map(Body::from_body)),
                BodyConcurrencyWrapper::new(limit.clone(), 1, AdmissionPolicy::Reject),
            ),
        );
        // Server installs configured compression during startup, after this
        // registration, so this first layer scopes the compressed response body.
        server
            .get_router()
            .add_pathway_wrapper(wrapper, |_: &Request<Body>| RequestContext::new());
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let socket = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        let (mut sender, connection) = hyper::client::conn::http2::handshake(
            hyper_util::rt::TokioExecutor::new(),
            hyper_util::rt::TokioIo::new(socket),
        )
        .await
        .unwrap();
        let connection = tokio::spawn(async move { connection.await });
        let request = |path: &str| {
            hyper::Request::builder()
                .uri(format!("http://localhost:{port}{path}"))
                .header("accept-encoding", "gzip")
                .body(Empty::<Bytes>::new())
                .unwrap()
        };
        let response = sender.send_request(request("/stream")).await.unwrap();
        assert_eq!(response.version(), hyper::Version::HTTP_2);
        assert_eq!(response.headers()["content-encoding"], "gzip");
        let mut body = response.into_body();
        let frame = body.frame().await.unwrap().unwrap();
        assert!(!frame.into_data().unwrap().is_empty());
        assert_eq!(limit.available(), 0);
        let rejected = sender.send_request(request("/fast")).await.unwrap();
        assert_eq!(rejected.status(), StatusCode::SERVICE_UNAVAILABLE);
        rejected.into_body().collect().await.unwrap();
        drop(body);
        tokio::time::timeout(Duration::from_secs(4), dropped.notified())
            .await
            .expect("reset must drop source");
        tokio::time::timeout(Duration::from_secs(4), async {
            while limit.available() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("reset must release capacity");
        let recovered = sender.send_request(request("/fast")).await.unwrap();
        assert_eq!(recovered.status(), StatusCode::OK);
        assert_eq!(recovered.headers()["content-encoding"], "gzip");
        let bytes = recovered.into_body().collect().await.unwrap().to_bytes();
        let mut decoded = Vec::new();
        flate2::read::GzDecoder::new(bytes.as_ref())
            .read_to_end(&mut decoded)
            .unwrap();
        assert_eq!(decoded, vec![b'x'; 4096]);
        drop(sender);
        connection.abort();
        shutdown.request();
    })
    .await
    .expect("compressed body concurrency test timed out");
}
