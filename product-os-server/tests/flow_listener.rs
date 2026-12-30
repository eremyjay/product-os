#![cfg(all(feature = "framework-flow", feature = "executor_tokio"))]

use product_os_flow::Router;
use product_os_log_trace::LogTrace;
use product_os_server::ServerShutdown;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn standalone_http_listener_starts_and_drains() {
    let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = reserved.local_addr().unwrap();
    drop(reserved);

    let mut router = Router::new();
    router.add_get("/", || async { "hello from Flow" });
    let shutdown = ServerShutdown::new(Duration::from_secs(2));
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let task = tokio::spawn(product_os_server::serve_flow_http_with_policy_readiness(
        address,
        router,
        false,
        LogTrace::noop(),
        Some(shutdown.clone()),
        None,
        Some(ready_tx),
    ));
    tokio::time::timeout(Duration::from_secs(5), ready_rx)
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_string(&mut response))
        .await
        .unwrap()
        .unwrap();
    assert!(response.starts_with("HTTP/1.1 200"));
    assert!(response.ends_with("hello from Flow"));

    shutdown.request();
    tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[cfg(feature = "pathway")]
#[tokio::test]
async fn pathway_dispatch_propagates_context_and_drains_active_requests() {
    use product_os_flow::{Body, Request, Response};
    use product_os_router::pathway::{service_fn_with_context, RequestContext};
    use std::{
        convert::Infallible,
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        },
    };

    let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = reserved.local_addr().unwrap();
    drop(reserved);
    let calls = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let (token_sender, mut token_receiver) = tokio::sync::mpsc::unbounded_channel();
    let service = service_fn_with_context({
        let calls = calls.clone();
        let started = started.clone();
        let release = release.clone();
        move |request: Request<Body>, context: RequestContext| {
            let calls = calls.clone();
            let started = started.clone();
            let release = release.clone();
            token_sender
                .send(context.cancellation().unwrap().clone())
                .unwrap();
            async move {
                assert!(context.deadline().is_none());
                assert!(!context
                    .cancellation()
                    .expect("server cancellation scope")
                    .is_cancelled());
                assert!(request
                    .extensions()
                    .get::<product_os_flow::ConnectInfo<std::net::SocketAddr>>()
                    .is_some());
                calls.fetch_add(1, Ordering::SeqCst);
                started.notify_one();
                release.notified().await;
                Ok::<_, Infallible>(Response::new(Body::from("native pathway")))
            }
        }
    });
    let mut router = Router::new();
    router.add_pathway_service("/", service, |_: &Request<Body>| {
        panic!("server must provide the native context")
    });
    let shutdown = ServerShutdown::new(Duration::from_secs(5));
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(product_os_server::serve_flow_http_with_policy_readiness(
        address,
        router,
        true,
        LogTrace::noop(),
        Some(shutdown.clone()),
        None,
        Some(ready_tx),
    ));
    tokio::time::timeout(Duration::from_secs(5), ready_rx)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let client = tokio::spawn(async move {
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut response = String::new();
        tokio::time::timeout(Duration::from_secs(5), stream.read_to_string(&mut response))
            .await
            .unwrap()
            .unwrap();
        response
    });
    tokio::time::timeout(Duration::from_secs(5), started.notified())
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let token = token_receiver.recv().await.unwrap();
    shutdown.request();
    assert!(
        !token.is_cancelled(),
        "graceful drain leaves active work running"
    );
    release.notify_one();
    let response = client.await.unwrap();
    assert!(response.starts_with("HTTP/1.1 200"));
    assert!(response.ends_with("native pathway"));
    assert!(
        token.is_cancelled(),
        "response completion ends the request scope"
    );
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}

#[cfg(feature = "pathway")]
#[tokio::test]
async fn disconnected_http_client_cancels_active_request_scope() {
    use product_os_flow::{Body, Request, Response};
    use product_os_router::pathway::{service_fn_with_context, RequestContext};
    use std::convert::Infallible;

    let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = reserved.local_addr().unwrap();
    drop(reserved);
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let service = service_fn_with_context(move |_: Request<Body>, context: RequestContext| {
        sender
            .send(context.cancellation().unwrap().clone())
            .unwrap();
        std::future::pending::<Result<Response<Body>, Infallible>>()
    });
    let mut router = Router::new();
    router.add_pathway_service("/", service, |_: &Request<Body>| {
        panic!("server context expected")
    });
    let shutdown = ServerShutdown::new(Duration::from_millis(100));
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(product_os_server::serve_flow_http_with_policy_readiness(
        address,
        router,
        false,
        LogTrace::noop(),
        Some(shutdown.clone()),
        None,
        Some(ready_tx),
    ));
    ready_rx.await.unwrap().unwrap();
    let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
    client
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    let token = tokio::time::timeout(Duration::from_secs(5), receiver.recv())
        .await
        .unwrap()
        .unwrap();
    drop(client);
    let result = tokio::time::timeout(Duration::from_secs(2), token.cancelled()).await;
    shutdown.request();
    let _ = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    result.expect("client disconnect should cancel request scope");
}

#[cfg(feature = "pathway")]
#[tokio::test]
async fn shutdown_deadline_cancels_active_request_scope() {
    use product_os_flow::{Body, Request, Response};
    use product_os_router::pathway::{service_fn_with_context, RequestContext};
    use std::convert::Infallible;

    let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = reserved.local_addr().unwrap();
    drop(reserved);
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let service = service_fn_with_context(move |_: Request<Body>, context: RequestContext| {
        sender
            .send(context.cancellation().unwrap().clone())
            .unwrap();
        std::future::pending::<Result<Response<Body>, Infallible>>()
    });
    let mut router = Router::new();
    router.add_pathway_service("/", service, |_: &Request<Body>| {
        panic!("server context expected")
    });
    let shutdown = ServerShutdown::new(Duration::from_millis(100));
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(product_os_server::serve_flow_http_with_policy_readiness(
        address,
        router,
        false,
        LogTrace::noop(),
        Some(shutdown.clone()),
        None,
        Some(ready_tx),
    ));
    ready_rx.await.unwrap().unwrap();
    let mut client = tokio::net::TcpStream::connect(address).await.unwrap();
    client
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
        .await
        .unwrap();
    let token = tokio::time::timeout(Duration::from_secs(5), receiver.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(!token.is_cancelled());
    shutdown.request();
    tokio::time::timeout(Duration::from_secs(5), token.cancelled())
        .await
        .expect("shutdown deadline should cancel active request scope");
    let result = tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap();
    let error = result.expect_err("forced drain reports its deadline");
    assert!(error.to_string().contains("drain deadline exceeded"));
}

#[cfg(all(feature = "pathway", feature = "sse"))]
#[tokio::test]
async fn pathway_http_stream_delivers_first_chunk_before_producer_finishes() {
    use product_os_flow::{Body, Request, Response};
    use product_os_router::pathway::{service_fn_with_context, RequestContext};
    use std::{convert::Infallible, sync::Arc};
    let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = reserved.local_addr().unwrap();
    drop(reserved);
    let release = Arc::new(tokio::sync::Notify::new());
    let (token_sender, mut token_receiver) = tokio::sync::mpsc::unbounded_channel();
    let service = service_fn_with_context({
        let release = release.clone();
        move |_: Request<Body>, context: RequestContext| {
            let release = release.clone();
            token_sender
                .send(context.cancellation().unwrap().clone())
                .unwrap();
            async move {
                let stream = futures::stream::unfold((0, release), |(state, release)| async move {
                    match state {
                        0 => Some((
                            Ok::<_, std::io::Error>(product_os_flow::Bytes::from_static(b"first")),
                            (1, release),
                        )),
                        1 => {
                            release.notified().await;
                            Some((
                                Ok(product_os_flow::Bytes::from_static(b"second")),
                                (2, release),
                            ))
                        }
                        _ => None,
                    }
                });
                Ok::<_, Infallible>(Response::new(Body::from_stream(stream)))
            }
        }
    });
    let mut router = Router::new();
    router.add_pathway_service("/", service, |_: &Request<Body>| {
        panic!("server context expected")
    });
    let shutdown = ServerShutdown::new(Duration::from_secs(5));
    let (ready_tx, ready_rx) = tokio::sync::oneshot::channel();
    let server = tokio::spawn(product_os_server::serve_flow_http_with_policy_readiness(
        address,
        router,
        false,
        LogTrace::noop(),
        Some(shutdown.clone()),
        None,
        Some(ready_tx),
    ));
    tokio::time::timeout(Duration::from_secs(5), ready_rx)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream
        .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut received = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !received.windows(5).any(|part| part == b"first") {
            let mut buffer = [0; 1024];
            let size = stream.read(&mut buffer).await.unwrap();
            assert_ne!(size, 0);
            received.extend_from_slice(&buffer[..size]);
        }
    })
    .await
    .unwrap();
    assert!(!received.windows(6).any(|part| part == b"second"));
    let token = token_receiver.recv().await.unwrap();
    assert!(
        token.is_cancelled(),
        "scope ends before streaming body completes"
    );
    release.notify_one();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut received))
        .await
        .unwrap()
        .unwrap();
    assert!(received.windows(6).any(|part| part == b"second"));
    shutdown.request();
    tokio::time::timeout(Duration::from_secs(5), server)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
}
