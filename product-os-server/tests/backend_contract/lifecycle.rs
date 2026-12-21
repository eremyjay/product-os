use product_os_async_executor::TokioExecutor;
use crate::backend_contract_support::{app, inspect_body, AppState};
use product_os_server::backend::{ProductOSServer, ServerConfig, ServerShutdown};
use std::{net::TcpListener, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::{sleep, timeout},
};

fn server(
    port: u16,
    shutdown: ServerShutdown,
) -> ProductOSServer<AppState, TokioExecutor, tokio::runtime::Handle> {
    let mut config = ServerConfig::new();
    config.network.host = "127.0.0.1".into();
    config.network.port = port;
    config.network.secure = false;
    let mut server = ProductOSServer::new_with_state_with_config(config, AppState::default());
    let mut router = app(AppState::default());
    router.add_backend_post("/inspect", inspect_body);
    server.set_router(router);
    server.set_listener_shutdown(Some(shutdown));
    server
}

#[tokio::test]
async fn occupied_address_reports_bind_error() {
    let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = occupied.local_addr().unwrap().port();
    let mut server = server(port, ServerShutdown::new(Duration::from_secs(1)));
    let result = timeout(
        Duration::from_secs(5),
        server.create_http_server(true, false, Some(port), None, false),
    )
    .await
    .expect("bind failure must return promptly");
    assert!(result.is_err(), "occupied port must fail");
}

#[tokio::test]
async fn background_start_waits_for_listener_readiness_and_returns_bind_error() {
    let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = occupied.local_addr().unwrap().port();
    let mut server = server(port, ServerShutdown::new(Duration::from_secs(1)));
    let result = timeout(
        Duration::from_secs(5),
        server.create_http_server(false, false, Some(port), None, false),
    )
    .await
    .expect("background startup must report readiness promptly");
    assert!(
        result.is_err(),
        "occupied port must be returned to the caller"
    );
}

#[tokio::test]
async fn listener_reads_streamed_request_trailers_and_shuts_down() {
    let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reservation.local_addr().unwrap().port();
    let shutdown = ServerShutdown::new(Duration::from_secs(2));
    let mut server = server(port, shutdown.clone());
    drop(reservation);
    let listener = tokio::spawn(async move {
        server
            .create_http_server(true, false, Some(port), None, false)
            .await
    });
    let mut stream = timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await {
                break stream;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("listener readiness");
    stream.write_all(b"POST /inspect HTTP/1.1\r\nHost: localhost\r\nTransfer-Encoding: chunked\r\nTrailer: x-checksum\r\nConnection: close\r\n\r\n3\r\nabc\r\n").await.unwrap();
    // Leave the body incomplete briefly to exercise a slow sender.
    sleep(Duration::from_millis(30)).await;
    stream
        .write_all(b"3\r\ndef\r\n0\r\nx-checksum: valid\r\n\r\n")
        .await
        .unwrap();
    let mut response = Vec::new();
    timeout(Duration::from_secs(5), stream.read_to_end(&mut response))
        .await
        .expect("response timeout")
        .unwrap();
    let response = String::from_utf8(response).unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.contains("abcdef:valid"), "{response}");
    shutdown.request();
    timeout(Duration::from_secs(5), listener)
        .await
        .expect("shutdown timeout")
        .expect("listener task")
        .expect("listener result");
}

#[tokio::test]
async fn shutdown_drains_an_active_request() {
    use std::sync::Arc;
    use tokio::sync::Notify;

    let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reservation.local_addr().unwrap().port();
    let shutdown = ServerShutdown::new(Duration::from_secs(3));
    let mut server = server(port, shutdown.clone());
    let started = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let (handler_started, handler_release) = (started.clone(), release.clone());
    server.get_router().add_backend_get("/slow", move || {
        let (started, release) = (handler_started.clone(), handler_release.clone());
        async move {
            started.notify_one();
            release.notified().await;
            "drained"
        }
    });
    drop(reservation);
    let listener = tokio::spawn(async move {
        server
            .create_http_server(true, false, Some(port), None, false)
            .await
    });
    let mut stream = timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await {
                break stream;
            }
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("listener readiness");
    stream
        .write_all(b"GET /slow HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    timeout(Duration::from_secs(5), started.notified())
        .await
        .expect("handler started");
    shutdown.request();
    release.notify_one();
    let mut response = Vec::new();
    timeout(Duration::from_secs(5), stream.read_to_end(&mut response))
        .await
        .expect("drain timeout")
        .unwrap();
    let response = String::from_utf8(response).unwrap();
    assert!(
        response.starts_with("HTTP/1.1 200") && response.contains("drained"),
        "{response}"
    );
    timeout(Duration::from_secs(5), listener)
        .await
        .expect("shutdown timeout")
        .expect("listener task")
        .expect("listener result");
}
