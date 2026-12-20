//! Echo-style accept example (portable on macOS/Windows, Auto backend).
//!
//! Run: `cargo run --example echo_accept --features bridge_tokio`
//!
//! Listens on `127.0.0.1:9080` and reads then writes back a short greeting.

use std::net::SocketAddr;
use std::time::Duration;

use product_os_io_uring::{
    into_tokio_tcp_stream, AcceptServer, BackendPreference, FnHandler, RuntimeConfig,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let config = RuntimeConfig::builder()
        .workers(2)
        .backend(BackendPreference::Portable)
        .pin_cores(false)
        .build();

    let server = AcceptServer::new(config)?;
    println!("backend = {:?}", server.backend_used());
    let addr: SocketAddr = "127.0.0.1:9080".parse()?;
    println!("listening on {addr}");

    server.run(
        addr,
        FnHandler::new(|stream, peer| async move {
            let Ok(mut tcp) = into_tokio_tcp_stream(stream) else {
                return;
            };
            let mut buf = [0u8; 256];
            let _ = tcp.read(&mut buf).await;
            let msg = format!("hello {peer}\n");
            let _ = tcp.write_all(msg.as_bytes()).await;
            let _ = tcp.shutdown().await;
            let _ = Duration::from_millis(1);
        }),
    )?;
    Ok(())
}
