//! # Product OS : IO Uring
//!
//! Multi-backend accept/runtime facade:
//!
//! - **Linux**: `io_uring` via `tokio-uring`, with optional SQPOLL, IOPOLL, and
//!   kernel-registered buffers
//! - **macOS / Windows**: portable tokio (`kqueue` / IOCP) workers under the same API
//!
//! This crate is **not** an async executor (see `product-os-async-executor`) and does
//! **not** depend on Flow/hyper. Higher-level HTTP servers (e.g. Product OS Router
//! `flow_perf_native`) integrate by implementing [`ConnectionHandler`].
//!
//! ## Quick start
//!
//! ```rust,no_run
//! use product_os_io_uring::{
//!     AcceptServer, BackendPreference, FnHandler, RuntimeConfig,
//! };
//! use std::net::SocketAddr;
//!
//! fn main() -> Result<(), product_os_io_uring::Error> {
//!     let config = RuntimeConfig::builder()
//!         .workers(2)
//!         .backend(BackendPreference::Auto)
//!         .build();
//!     let server = AcceptServer::new(config)?;
//!     let addr: SocketAddr = "127.0.0.1:8080".parse().unwrap();
//!     server.run(addr, FnHandler::new(|_stream, peer| async move {
//!         let _ = peer;
//!     }))
//! }
//! ```
//!
//! ## Feature flags
//!
//! - `rt` / `net` / `portable` / `affinity` / `advanced` — enabled by default
//! - `bridge_tokio` — convert [`AcceptedStream`] to `tokio::net::TcpStream`
//! - runtime events use the consumer-injected `product-os-log-trace` hook
//!
//! ## Platform notes
//!
//! io_uring syscalls exist only on Linux. On other OSes, [`BackendPreference::Auto`]
//! selects the portable tokio backend. SQPOLL/IOPOLL/registered buffers are Linux-only;
//! with [`RuntimeConfigBuilder::strict_uring_features`](config::RuntimeConfigBuilder::strict_uring_features)
//! they error when unsupported.

#![warn(missing_docs)]
#![allow(clippy::module_name_repetitions)]

mod affinity;
mod buffer;
mod config;
mod error;
pub mod events;
mod features;
mod listener;
mod registered;

#[cfg(feature = "rt")]
mod runtime;

#[cfg(feature = "net")]
pub mod net;

pub use affinity::{
    get_core_ids, pin_current_thread, try_pin_current_thread,
    try_pin_current_thread_with_log_trace, CoreId,
};
pub use buffer::{get as get_buffer, return_buf, PooledBuffer};
pub use config::{
    BackendKind, BackendPreference, BufferPoolConfig, RuntimeConfig, RuntimeConfigBuilder,
};
pub use error::{Error, Result};
pub use features::{
    io_uring_backend_available, iopoll_available, registered_buffers_available, sqpoll_available,
};
pub use listener::{
    create_reuseport_listener, create_reuseport_listener_nonblocking,
    create_reuseport_listener_nonblocking_with_log_trace, create_reuseport_listener_with_log_trace,
};
pub use registered::{allocate_buffer_vecs, RegisteredBuffers};

#[cfg(feature = "net")]
pub use net::{AcceptServer, AcceptedStream, ConnectionHandler, FnHandler};

#[cfg(all(feature = "rt", feature = "net"))]
pub use runtime::{shutdown_channel, ShutdownHandle, ShutdownReceiver};

#[cfg(all(feature = "net", feature = "bridge_tokio"))]
pub use net::into_tokio_tcp_stream;

#[cfg(all(target_os = "linux", feature = "rt"))]
pub use runtime::apply_uring_builder;
