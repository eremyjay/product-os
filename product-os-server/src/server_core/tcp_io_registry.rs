//! Track TCP transports even after Hyper transfers them to an upgrade.
extern crate std as real_std;
#[allow(unused_imports)]
use self::real_std::{
    borrow::ToOwned,
    boxed::Box,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use core::{
    pin::Pin,
    task::{Context, Poll, Waker},
};
use real_std::{
    collections::HashMap,
    io,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

use crate::server_core::ServerShutdown;

trait Close: Send + Sync {
    fn close(&self);
}

#[derive(Default)]
struct Registry {
    next: AtomicU64,
    entries: Mutex<HashMap<u64, Weak<dyn Close>>>,
    changed: tokio::sync::Notify,
}

#[derive(Clone, Default)]
pub struct TcpIoRegistry(Arc<Registry>);

struct IoState<T> {
    io: Option<T>,
    _permit: Option<tokio::sync::OwnedSemaphorePermit>,
    reader: Option<Waker>,
    writer: Option<Waker>,
}

impl<T: Send> Close for Mutex<IoState<T>> {
    fn close(&self) {
        let mut state = self.lock().unwrap_or_else(|e| e.into_inner());
        state.io.take();
        state._permit.take();
        let reader = state.reader.take();
        let writer = state.writer.take();
        drop(state);
        if let Some(waker) = reader {
            waker.wake();
        }
        if let Some(waker) = writer {
            waker.wake();
        }
    }
}

pub struct TrackedIo<T> {
    state: Arc<Mutex<IoState<T>>>,
    registry: TcpIoRegistry,
    id: u64,
}

impl TcpIoRegistry {
    pub fn track<T: Send + 'static>(
        &self,
        io: T,
        permit: Option<tokio::sync::OwnedSemaphorePermit>,
    ) -> TrackedIo<T> {
        let id = self.0.next.fetch_add(1, Ordering::Relaxed);
        let state = Arc::new(Mutex::new(IoState {
            io: Some(io),
            _permit: permit,
            reader: None,
            writer: None,
        }));
        let erased: Arc<dyn Close> = state.clone();
        self.0
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, Arc::downgrade(&erased));
        TrackedIo {
            state,
            registry: self.clone(),
            id,
        }
    }

    pub async fn drain(&self, shutdown: Option<&ServerShutdown>) -> io::Result<()> {
        let Some(shutdown) = shutdown else {
            return Ok(());
        };
        let drained = tokio::time::timeout(shutdown.grace_period(), async {
            loop {
                let changed = self.0.changed.notified();
                if self
                    .0
                    .entries
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .is_empty()
                {
                    break;
                }
                changed.await;
            }
        })
        .await
        .is_ok();
        if !drained {
            let entries: real_std::vec::Vec<_> = self
                .0
                .entries
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .values()
                .filter_map(Weak::upgrade)
                .collect();
            for entry in entries {
                entry.close();
            }
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "TCP transport drain deadline exceeded",
            ));
        }
        Ok(())
    }
}

/// Report a transferred-transport deadline only if the listener did not already
/// report its own deadline.
pub fn finish_drain(
    listener: io::Result<()>,
    transport: io::Result<()>,
    trace: &product_os_log_trace::LogTrace,
) -> io::Result<()> {
    if listener.is_ok() && transport.is_err() {
        crate::server_core::events::emit_operation_failed(
            trace,
            "server",
            "tcp_transport_drain",
            "deadline_exceeded",
        );
    }
    listener.and(transport)
}

impl<T> Drop for TrackedIo<T> {
    fn drop(&mut self) {
        self.registry
            .0
            .entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.id);
        self.registry.0.changed.notify_one();
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for TrackedIo<T> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(io) = state.io.as_mut() else {
            return Poll::Ready(Ok(()));
        };
        let result = Pin::new(io).poll_read(cx, buf);
        if result.is_pending() {
            state.reader = Some(cx.waker().clone());
        }
        result
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for TrackedIo<T> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(io) = state.io.as_mut() else {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        };
        let result = Pin::new(io).poll_write(cx, buf);
        if result.is_pending() {
            state.writer = Some(cx.waker().clone());
        }
        result
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(io) = state.io.as_mut() else {
            return Poll::Ready(Err(io::ErrorKind::BrokenPipe.into()));
        };
        let result = Pin::new(io).poll_flush(cx);
        if result.is_pending() {
            state.writer = Some(cx.waker().clone());
        }
        result
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(io) = state.io.as_mut() else {
            return Poll::Ready(Ok(()));
        };
        let result = Pin::new(io).poll_shutdown(cx);
        if result.is_pending() {
            state.writer = Some(cx.waker().clone());
        }
        result
    }
}
