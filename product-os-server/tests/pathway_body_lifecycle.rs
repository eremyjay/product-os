#![cfg(all(
    feature = "framework-flow",
    feature = "core",
    feature = "executor_tokio",
    feature = "sse"
))]

use product_os_async_executor::TokioExecutor;
use product_os_flow::{Body, Request, Response};
use product_os_router::pathway::{service_fn, RequestContext};
use product_os_server::backend::{ProductOSServer, ServerConfig};
use std::{convert::Infallible, sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct DropNotice(Arc<tokio::sync::Notify>);
impl Drop for DropNotice {
    fn drop(&mut self) {
        self.0.notify_one();
    }
}

async fn run_case(timeout: bool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = reserved.local_addr().unwrap().port();
        drop(reserved);
        let mut config = ServerConfig::new();
        config.network.host = "127.0.0.1".into();
        config.network.port = port;
        config.network.secure = false;
        config.network.protocol = "http".into();
        config.http3.max_requests = 1;
        if timeout {
            config.http3.max_response_body_secs = Some(1);
        }
        let mut server: ProductOSServer<(), TokioExecutor, tokio::runtime::Handle> =
            ProductOSServer::new_with_config(config);
        let dropped = Arc::new(tokio::sync::Notify::new());
        let service = service_fn({
            let dropped = dropped.clone();
            move |_: Request<Body>| {
                let guard = DropNotice(dropped.clone());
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
        let shutdown = server.shutdown_handle().unwrap();
        server.start(false).await.unwrap();
        let mut client = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        client
            .write_all(b"GET /stream HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .await
            .unwrap();
        let mut received = Vec::new();
        while !received.windows(5).any(|part| part == b"first") {
            let mut bytes = [0; 1024];
            let n = client.read(&mut bytes).await.unwrap();
            assert_ne!(n, 0);
            received.extend_from_slice(&bytes[..n]);
        }
        if !timeout {
            drop(client);
        }
        tokio::time::timeout(Duration::from_secs(4), dropped.notified())
            .await
            .expect("stream producer should be dropped");
        let mut next = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        next.write_all(b"GET /fast HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut response = String::new();
        next.read_to_string(&mut response).await.unwrap();
        assert!(response.starts_with("HTTP/1.1 200"), "{response}");
        assert!(response.ends_with("ok"));
        shutdown.request();
    })
    .await
    .expect("response-body lifecycle test timed out");
}

#[tokio::test]
async fn stream_disconnect_drops_producer_and_releases_capacity() {
    run_case(false).await;
}

#[tokio::test]
async fn stream_timeout_drops_producer_and_releases_capacity() {
    run_case(true).await;
}
