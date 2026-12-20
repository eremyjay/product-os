//! Accepted connection stream abstraction across backends.

use std::net::SocketAddr;

/// A TCP stream accepted by [`super::AcceptServer`].
///
/// On Linux with the io_uring backend this is typically the `Uring` variant.
/// The portable backend always yields [`AcceptedStream::Tokio`].
pub enum AcceptedStream {
    /// `tokio-uring` TCP stream (Linux io_uring backend).
    #[cfg(target_os = "linux")]
    Uring(tokio_uring::net::TcpStream),
    /// Standard Tokio TCP stream (portable backend, or after bridging).
    Tokio(tokio::net::TcpStream),
}

impl AcceptedStream {
    /// Peer address if the underlying type exposes it (best-effort).
    pub fn try_peer_addr(&self) -> std::io::Result<SocketAddr> {
        match self {
            #[cfg(target_os = "linux")]
            Self::Uring(_) => Err(std::io::Error::new(
                std::io::ErrorKind::Unsupported,
                "peer addr not cached on uring stream; use accept peer",
            )),
            Self::Tokio(s) => s.peer_addr(),
        }
    }
}

// Avoid requiring tokio-uring's stream to implement Debug, and do not expose peers.
impl std::fmt::Debug for AcceptedStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let backend = match self {
            #[cfg(target_os = "linux")]
            Self::Uring(_) => "io_uring",
            Self::Tokio(_) => "portable",
        };
        f.debug_struct("AcceptedStream")
            .field("backend", &backend)
            .finish_non_exhaustive()
    }
}
