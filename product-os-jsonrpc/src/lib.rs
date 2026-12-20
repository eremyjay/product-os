//! Product OS JSON-RPC 2.0 transport over stdio.
//!
//! Provides generic message types, dual framing (newline-delimited and
//! `Content-Length`), a handler trait, server loop, and optional child-process client.

#![warn(missing_docs)]

pub mod error;
pub mod events;
pub mod framing;
pub mod handler;
pub mod server;
pub mod types;

#[cfg(feature = "client")]
pub mod client;

pub use error::{JsonRpcError, Result};
pub use framing::{read_message, write_line, write_message, StdioFraming};
pub use handler::{dispatch, dispatch_full, DispatchResult, HandlerOutcome, JsonRpcHandler};
pub use types::{
    notification, response_err, response_ok, JsonRpcErrorObject, JsonRpcId, JsonRpcMessage,
};

#[cfg(feature = "stdio")]
pub use server::{
    run_stdio_loop, run_stdio_loop_with_log_trace, run_stdio_loop_with_log_trace_and_lifecycle,
    serve_stdio, serve_stdio_with_log_trace, serve_stdio_with_log_trace_and_lifecycle,
    shutdown_signal, StdioServerExit,
};

#[cfg(feature = "client")]
pub use client::{JsonRpcClient, JsonRpcTerminationHandle};
