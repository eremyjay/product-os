#![cfg(all(
    feature = "framework-flow",
    feature = "compression",
    feature = "sse",
    feature = "core",
    feature = "executor_tokio"
))]

use http_body_util::{BodyExt, Empty};
use product_os_async_executor::TokioExecutor;
use product_os_flow::Bytes;
#[cfg(feature = "pathway")]
use product_os_flow::{Body, Request, Response};
#[cfg(feature = "pathway")]
use product_os_router::pathway::{service_fn_with_context, RequestContext};
use product_os_server::{Compression, ProductOSServer, ServerConfig};
#[cfg(feature = "pathway")]
use std::{convert::Infallible, sync::Arc};
use std::{io::Read, time::Duration};

#[cfg(feature = "pathway")]
struct DropNotice(Arc<tokio::sync::Notify>);
#[cfg(feature = "pathway")]
impl Drop for DropNotice {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

async fn connect(
    port: u16,
) -> (
    hyper::client::conn::http1::SendRequest<Empty<Bytes>>,
    tokio::task::JoinHandle<()>,
) {
    let stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let (sender, connection) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .unwrap();
    let task = tokio::spawn(async move {
        let _ = connection.await;
    });
    (sender, task)
}

#[tokio::test]
#[cfg(feature = "pathway")]
async fn server_compresses_native_context_and_drops_cancelled_stream() {
    tokio::time::timeout(Duration::from_secs(15), async {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        drop(socket);
        let mut config = ServerConfig::new();
        config.network.host = "127.0.0.1".into();
        config.network.port = port;
        config.network.secure = false;
        config.network.protocol = "http".into();
        config.compression = Some(Compression {
            enable: true,
            gzip: true,
            deflate: false,
            brotli: false,
        });
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
            ProductOSServer::new_with_config(config);
        let (tokens, mut received) = tokio::sync::mpsc::unbounded_channel();
        let dropped = Arc::new(tokio::sync::Notify::new());
        let service = service_fn_with_context({
            let dropped = dropped.clone();
            move |request: Request<Body>, context: RequestContext| {
                tokens
                    .send(context.cancellation().unwrap().clone())
                    .unwrap();
                let dropped = dropped.clone();
                async move {
                    let body = if request.uri().path() == "/stream" {
                        let guard = DropNotice(dropped);
                        let stream =
                            futures::stream::unfold((0u8, guard), |(state, guard)| async move {
                                if state == 0 {
                                    let data: Vec<u8> = (0..65536)
                                        .map(|i| ((i * 131 + i / 251) % 256) as u8)
                                        .collect();
                                    Some((Ok::<_, std::io::Error>(Bytes::from(data)), (1, guard)))
                                } else {
                                    std::future::pending().await
                                }
                            });
                        Body::from_stream(stream)
                    } else {
                        Body::from(vec![b'x'; 4096])
                    };
                    Ok::<_, Infallible>(Response::new(body))
                }
            }
        });
        for path in ["/large", "/stream"] {
            server
                .get_router()
                .add_pathway_service(path, service.clone(), |_: &Request<Body>| {
                    panic!("server context expected")
                });
        }
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let (mut sender, connection) = connect(port).await;
        let request = hyper::Request::builder()
            .uri("/large")
            .header("host", "localhost")
            .body(Empty::<Bytes>::new())
            .unwrap();
        let response = sender.send_request(request).await.unwrap();
        assert!(!response.headers().contains_key("content-encoding"));
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            vec![b'x'; 4096]
        );
        let request = hyper::Request::builder()
            .uri("/large")
            .header("host", "localhost")
            .header("accept-encoding", "gzip;q=0, identity;q=1")
            .body(Empty::<Bytes>::new())
            .unwrap();
        let response = sender.send_request(request).await.unwrap();
        assert!(!response.headers().contains_key("content-encoding"));
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            vec![b'x'; 4096]
        );
        let request = hyper::Request::builder()
            .uri("/large")
            .header("host", "localhost")
            .header("accept-encoding", "gzip")
            .body(Empty::<Bytes>::new())
            .unwrap();
        let response = sender.send_request(request).await.unwrap();
        assert_eq!(response.headers()["content-encoding"], "gzip");
        assert!(!response.headers().contains_key("content-length"));
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let mut decoded = Vec::new();
        flate2::read::GzDecoder::new(bytes.as_ref())
            .read_to_end(&mut decoded)
            .unwrap();
        assert_eq!(decoded, vec![b'x'; 4096]);
        assert!(received.recv().await.unwrap().is_cancelled());
        let request = hyper::Request::builder()
            .uri("/stream")
            .header("host", "localhost")
            .header("accept-encoding", "gzip")
            .body(Empty::<Bytes>::new())
            .unwrap();
        let response = sender.send_request(request).await.unwrap();
        assert_eq!(response.headers()["content-encoding"], "gzip");
        assert!(received.recv().await.unwrap().is_cancelled());
        drop(response);
        drop(sender);
        connection.abort();
        tokio::time::timeout(Duration::from_secs(3), dropped.notified())
            .await
            .expect("compressed source should be dropped");
        shutdown.request();
    })
    .await
    .expect("compression listener timed out");
}

#[tokio::test]
#[cfg(all(feature = "framework-flow", not(feature = "pathway")))]
async fn legacy_flow_server_still_compresses_responses() {
    tokio::time::timeout(Duration::from_secs(10), async {
        let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = socket.local_addr().unwrap().port();
        drop(socket);
        let mut config = ServerConfig::new();
        config.network.host = "127.0.0.1".into();
        config.network.port = port;
        config.network.secure = false;
        config.network.protocol = "http".into();
        config.compression = Some(Compression {
            enable: true,
            gzip: true,
            deflate: false,
            brotli: false,
        });
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
            ProductOSServer::new_with_config(config);
        server
            .get_router()
            .add_get("/large", || async { "x".repeat(4096) });
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let (mut sender, connection) = connect(port).await;
        let request = hyper::Request::builder()
            .uri("/large")
            .header("host", "localhost")
            .body(Empty::<Bytes>::new())
            .unwrap();
        let response = sender.send_request(request).await.unwrap();
        assert!(!response.headers().contains_key("content-encoding"));
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            vec![b'x'; 4096]
        );
        let request = hyper::Request::builder()
            .uri("/large")
            .header("host", "localhost")
            .header("accept-encoding", "gzip;q=0, identity;q=1")
            .body(Empty::<Bytes>::new())
            .unwrap();
        let response = sender.send_request(request).await.unwrap();
        assert!(!response.headers().contains_key("content-encoding"));
        assert_eq!(
            response.into_body().collect().await.unwrap().to_bytes(),
            vec![b'x'; 4096]
        );
        let request = hyper::Request::builder()
            .uri("/large")
            .header("host", "localhost")
            .header("accept-encoding", "gzip")
            .body(Empty::<Bytes>::new())
            .unwrap();
        let response = sender.send_request(request).await.unwrap();
        assert_eq!(response.headers()["content-encoding"], "gzip");
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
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
    .expect("legacy compression listener timed out");
}

#[tokio::test]
#[cfg(feature = "pathway")]
async fn http2_compressed_stream_reset_releases_capacity_on_same_connection() {
    tokio::time::timeout(Duration::from_secs(15), async {
        let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = reserved.local_addr().unwrap().port();
        drop(reserved);
        let mut config = ServerConfig::new();
        config.network.host = "127.0.0.1".into();
        config.network.port = port;
        config.network.secure = false;
        config.network.protocol = "http".into();
        config.http3.max_requests = 1;
        config.compression = Some(Compression {
            enable: true,
            gzip: true,
            deflate: false,
            brotli: false,
        });
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
            ProductOSServer::new_with_config(config);
        let dropped = Arc::new(tokio::sync::Notify::new());
        let tokens = Arc::new(std::sync::Mutex::new(Vec::new()));
        let service = service_fn_with_context({
            let dropped = dropped.clone();
            let tokens = tokens.clone();
            move |request: Request<Body>, context: RequestContext| {
                tokens
                    .lock()
                    .unwrap()
                    .push(context.cancellation().unwrap().clone());
                let dropped = dropped.clone();
                async move {
                    let body = if request.uri().path() == "/stream" {
                        let guard = DropNotice(dropped);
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
                                    Some((
                                        Ok::<_, std::io::Error>(Bytes::from(data)),
                                        (true, guard),
                                    ))
                                }
                            });
                        Body::from_stream(stream)
                    } else {
                        Body::from(vec![b'x'; 4096])
                    };
                    Ok::<_, Infallible>(Response::new(body))
                }
            }
        });
        for path in ["/stream", "/fast"] {
            server
                .get_router()
                .add_pathway_service(path, service.clone(), |_: &Request<Body>| {
                    panic!("server context expected")
                });
        }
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
        let make_request = |path: &str| {
            hyper::Request::builder()
                .uri(format!("http://localhost:{port}{path}"))
                .header("accept-encoding", "gzip")
                .body(Empty::<Bytes>::new())
                .unwrap()
        };
        let response = sender.send_request(make_request("/stream")).await.unwrap();
        assert_eq!(response.version(), hyper::Version::HTTP_2);
        assert_eq!(response.headers()["content-encoding"], "gzip");
        let mut body = response.into_body();
        let frame = tokio::time::timeout(Duration::from_secs(3), body.frame())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(!frame.into_data().unwrap().is_empty());
        let limited = sender.send_request(make_request("/fast")).await.unwrap();
        assert_eq!(limited.status(), hyper::StatusCode::SERVICE_UNAVAILABLE);
        limited.into_body().collect().await.unwrap();
        drop(body);
        tokio::time::timeout(Duration::from_secs(3), dropped.notified())
            .await
            .expect("reset must drop compressed source");
        let recovered = sender.send_request(make_request("/fast")).await.unwrap();
        assert_eq!(recovered.status(), hyper::StatusCode::OK);
        assert_eq!(recovered.version(), hyper::Version::HTTP_2);
        assert_eq!(recovered.headers()["content-encoding"], "gzip");
        let bytes = recovered.into_body().collect().await.unwrap().to_bytes();
        let mut decoded = Vec::new();
        flate2::read::GzDecoder::new(bytes.as_ref())
            .read_to_end(&mut decoded)
            .unwrap();
        assert_eq!(decoded, vec![b'x'; 4096]);
        let tokens = tokens.lock().unwrap();
        assert_eq!(tokens.len(), 2);
        assert!(tokens.iter().all(|token| token.is_cancelled()));
        drop(tokens);
        drop(sender);
        connection.abort();
        shutdown.request();
    })
    .await
    .expect("HTTP/2 compression cancellation test timed out");
}
