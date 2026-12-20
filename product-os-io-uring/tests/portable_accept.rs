//! Portable accept smoke test (macOS / Linux / Windows).

#![cfg(all(feature = "net", feature = "portable", feature = "bridge_tokio"))]

use std::io::Read;
use std::net::TcpStream;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use product_os_io_uring::{
    into_tokio_tcp_stream, AcceptServer, BackendPreference, FnHandler, RuntimeConfig,
};
use tokio::io::AsyncWriteExt;

#[test]
fn portable_accept_one_connection() {
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = probe.local_addr().unwrap();
    drop(probe);

    let (ready_tx, ready_rx) = mpsc::channel::<()>();
    let (done_tx, done_rx) = mpsc::channel::<()>();

    thread::spawn(move || {
        let config = RuntimeConfig::builder()
            .workers(1)
            .backend(BackendPreference::Portable)
            .pin_cores(false)
            .reuse_port(false)
            .build();
        let server = AcceptServer::new(config).unwrap();
        let _ = ready_tx.send(());
        let _ = server.run(
            addr,
            FnHandler::new(move |stream, _peer| {
                let done_tx = done_tx.clone();
                async move {
                    if let Ok(mut tcp) = into_tokio_tcp_stream(stream) {
                        let _ = tcp.write_all(b"ok").await;
                    }
                    let _ = done_tx.send(());
                }
            }),
        );
    });

    ready_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("server failed to start");
    thread::sleep(Duration::from_millis(30));

    let mut client = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut buf = [0u8; 8];
    let n = client.read(&mut buf).unwrap();
    assert_eq!(&buf[..n], b"ok");

    done_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("handler did not finish");
    // AcceptServer workers run forever; abandoning the thread is intentional for this smoke test.
}

#[test]
fn worker_bind_failure_returns_without_waiting_for_other_workers() {
    let occupied = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = occupied.local_addr().unwrap();
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        let config = RuntimeConfig::builder()
            .workers(2)
            .backend(BackendPreference::Portable)
            .pin_cores(false)
            .reuse_port(false)
            .build();
        let server = AcceptServer::new(config).unwrap();
        let result = server.run(addr, FnHandler::new(|_, _| async {}));
        let _ = done_tx.send(result);
    });
    let result = done_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("worker failure was not supervised");
    assert!(result.is_err());
    drop(occupied);
}

#[test]
fn shutdown_request_stops_accept_workers() {
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = probe.local_addr().unwrap();
    drop(probe);
    let (shutdown, receiver) = product_os_io_uring::shutdown_channel();
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        let config = RuntimeConfig::builder()
            .workers(1)
            .backend(BackendPreference::Portable)
            .pin_cores(false)
            .reuse_port(false)
            .build();
        let server = AcceptServer::new(config).unwrap();
        let result = server.run_with_shutdown(addr, FnHandler::new(|_, _| async {}), receiver);
        let _ = done_tx.send(result);
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        if TcpStream::connect_timeout(&addr, Duration::from_millis(50)).is_ok() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "server did not listen"
        );
        thread::sleep(Duration::from_millis(10));
    }
    assert!(shutdown.request_shutdown());
    done_rx
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    assert!(!shutdown.request_shutdown());
}

#[test]
fn shutdown_drains_active_handlers_before_returning() {
    let probe = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = probe.local_addr().unwrap();
    drop(probe);
    let (shutdown, receiver) = product_os_io_uring::shutdown_channel();
    let (started_tx, started_rx) = mpsc::channel();
    let (finished_tx, finished_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        let config = RuntimeConfig::builder()
            .workers(1)
            .backend(BackendPreference::Portable)
            .pin_cores(false)
            .reuse_port(false)
            .drain_timeout(Duration::from_secs(2))
            .build();
        let server = AcceptServer::new(config).unwrap();
        let handler = FnHandler::new(move |_, _| {
            let started = started_tx.clone();
            let finished = finished_tx.clone();
            async move {
                // Handler futures stay on the accepting worker for both backends.
                let local = std::rc::Rc::new(());
                let _ = started.send(());
                tokio::time::sleep(Duration::from_millis(100)).await;
                drop(local);
                let _ = finished.send(());
            }
        });
        let _ = done_tx.send(server.run_with_shutdown(addr, handler, receiver));
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let _client = loop {
        if let Ok(client) = TcpStream::connect_timeout(&addr, Duration::from_millis(50)) {
            break client;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "server did not listen"
        );
        thread::sleep(Duration::from_millis(10));
    };
    started_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(shutdown.request_shutdown());
    done_rx
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    finished_rx
        .try_recv()
        .expect("handler did not drain before shutdown");
}
