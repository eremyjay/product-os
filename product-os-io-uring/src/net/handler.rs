//! Connection handler trait and closure adaptor.

use std::future::Future;
use std::net::SocketAddr;

use super::stream::AcceptedStream;

/// Handles a single accepted connection.
///
/// Implement this trait or wrap a closure with [`FnHandler`].
/// Each handler future runs on its accepting worker, so it may hold non-`Send`
/// io_uring resources across await points.
pub trait ConnectionHandler: Clone + Send + Sync + 'static {
    /// Process `stream` from `peer`.
    fn handle(&self, stream: AcceptedStream, peer: SocketAddr) -> impl Future<Output = ()>;
}

/// Closure-based [`ConnectionHandler`].
#[derive(Clone)]
pub struct FnHandler<F> {
    f: F,
}

impl<F> FnHandler<F> {
    /// Wrap a connection-handling closure.
    pub fn new(f: F) -> Self {
        Self { f }
    }
}

impl<F, Fut> ConnectionHandler for FnHandler<F>
where
    F: Fn(AcceptedStream, SocketAddr) -> Fut + Clone + Send + Sync + 'static,
    Fut: Future<Output = ()> + 'static,
{
    fn handle(&self, stream: AcceptedStream, peer: SocketAddr) -> impl Future<Output = ()> {
        (self.f)(stream, peer)
    }
}
