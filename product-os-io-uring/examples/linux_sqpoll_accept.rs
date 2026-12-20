//! Linux SQPOLL accept example.
//!
//! Run on Linux: `cargo run --example linux_sqpoll_accept --features bridge_tokio`

use std::net::SocketAddr;

use product_os_io_uring::{
    into_tokio_tcp_stream, AcceptServer, BackendPreference, FnHandler, RuntimeConfig,
};
use tokio::io::AsyncWriteExt;

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if !cfg!(target_os = "linux") {
        eprintln!("linux_sqpoll_accept is intended for Linux; falling back to Portable");
    }

    let mut builder = RuntimeConfig::builder()
        .workers(2)
        .backend(if cfg!(target_os = "linux") {
            BackendPreference::IoUring
        } else {
            BackendPreference::Portable
        })
        .pin_cores(false);

    if cfg!(target_os = "linux") {
        builder = builder.sqpoll(100);
    }

    let server = AcceptServer::new(builder.build())?;
    println!("backend = {:?}", server.backend_used());
    let addr: SocketAddr = "127.0.0.1:9081".parse()?;
    println!("listening on {addr}");

    server.run(
        addr,
        FnHandler::new(|stream, peer| async move {
            if let Ok(mut tcp) = into_tokio_tcp_stream(stream) {
                let msg = format!("sqpoll-hello {peer}\n");
                let _ = tcp.write_all(msg.as_bytes()).await;
            }
        }),
    )?;
    Ok(())
}
