//! Networking: accept server, streams, handlers.

#[cfg(feature = "net")]
mod accept;
#[cfg(feature = "net")]
mod handler;
#[cfg(feature = "net")]
mod stream;

#[cfg(all(feature = "net", feature = "bridge_tokio"))]
mod convert;

#[cfg(feature = "net")]
pub use accept::AcceptServer;
#[cfg(feature = "net")]
pub use handler::{ConnectionHandler, FnHandler};
#[cfg(feature = "net")]
pub use stream::AcceptedStream;

#[cfg(all(feature = "net", feature = "bridge_tokio"))]
pub use convert::into_tokio_tcp_stream;
