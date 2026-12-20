//! Linux regression for accepting while completed handlers are reaped.
#![cfg(all(target_os = "linux", feature = "net", feature = "rt"))]

use product_os_io_uring::{
    shutdown_channel, AcceptServer, BackendPreference, FnHandler, RuntimeConfig,
};
use std::{
    net::{TcpListener, TcpStream},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[test]
#[ignore = "requires a Linux environment permitting io_uring and loopback"]
fn completed_handlers_do_not_discard_the_next_accept() {
    let reservation = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = reservation.local_addr().unwrap();
    drop(reservation);
    let (shutdown, receiver) = shutdown_channel();
    let (accepted_tx, accepted_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        let config = RuntimeConfig::builder()
            .workers(1)
            .backend(BackendPreference::IoUring)
            .pin_cores(false)
            .reuse_port(false)
            .build();
        let server = AcceptServer::new(config).unwrap();
        let result = server.run_with_shutdown(
            address,
            FnHandler::new(move |stream, _| {
                let accepted = accepted_tx.clone();
                async move {
                    let _ = accepted.send(());
                    drop(stream);
                }
            }),
            receiver,
        );
        let _ = done_tx.send(result);
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    let first = loop {
        if let Ok(stream) = TcpStream::connect_timeout(&address, Duration::from_millis(100)) {
            break stream;
        }
        assert!(Instant::now() < deadline, "listener did not start");
        thread::sleep(Duration::from_millis(10));
    };
    accepted_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    drop(first);
    for _ in 0..20 {
        // Let the worker reap the previous handler while accept is pending.
        thread::sleep(Duration::from_millis(10));
        let stream = TcpStream::connect_timeout(&address, Duration::from_secs(2)).unwrap();
        accepted_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("connection was not dispatched");
        drop(stream);
    }
    shutdown.request_shutdown();
    done_rx
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
}
