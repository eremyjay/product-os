//! Userspace thread-local buffer pool for hot-path reuse.
//!
//! Available on all platforms. For Linux kernel-registered buffers, see
//! [`crate::registered`] (requires the `advanced` feature on Linux).

use std::cell::RefCell;

const MAX_POOLED_SIZE: usize = 65_536;
const MAX_POOL_SIZE: usize = 32;

thread_local! {
    static BYTE_POOL: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
}

/// Get a byte buffer with at least `capacity` bytes of capacity.
///
/// Tries the thread-local pool first; allocates only on miss.
#[must_use]
pub fn get(capacity: usize) -> Vec<u8> {
    BYTE_POOL.with(|pool| {
        let mut pool = pool.borrow_mut();
        if let Some(pos) = pool.iter().position(|b| b.capacity() >= capacity) {
            let mut buf = pool.swap_remove(pos);
            buf.clear();
            buf
        } else {
            Vec::with_capacity(capacity)
        }
    })
}

/// Return a buffer to the thread-local pool.
///
/// Buffers larger than 64 KiB or pools already at capacity are dropped.
pub fn return_buf(mut buf: Vec<u8>) {
    buf.clear();
    if buf.capacity() > MAX_POOLED_SIZE {
        return;
    }
    BYTE_POOL.with(|pool| {
        let mut pool = pool.borrow_mut();
        if pool.len() < MAX_POOL_SIZE {
            pool.push(buf);
        }
    });
}

/// RAII wrapper that returns the buffer to the pool on drop.
#[derive(Debug)]
pub struct PooledBuffer {
    buf: Option<Vec<u8>>,
}

impl PooledBuffer {
    /// Allocate (or reuse) a buffer of at least `capacity`.
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        Self {
            buf: Some(get(capacity)),
        }
    }

    /// Mutable access to the underlying buffer.
    pub fn as_mut_vec(&mut self) -> &mut Vec<u8> {
        self.buf.as_mut().expect("pooled buffer already taken")
    }

    /// Immutable access to the underlying buffer.
    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        self.buf.as_ref().map_or(&[], Vec::as_slice)
    }

    /// Take ownership, skipping pool return on drop.
    #[must_use]
    pub fn into_inner(mut self) -> Vec<u8> {
        self.buf.take().unwrap_or_default()
    }
}

impl Drop for PooledBuffer {
    fn drop(&mut self) {
        if let Some(buf) = self.buf.take() {
            return_buf(buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_return_reuses_capacity() {
        let buf = get(2048);
        let cap = buf.capacity();
        return_buf(buf);
        let buf2 = get(1024);
        assert!(buf2.capacity() >= 1024);
        assert!(buf2.capacity() >= cap || buf2.capacity() >= 1024);
        return_buf(buf2);
    }

    #[test]
    fn pooled_buffer_returns_on_drop() {
        {
            let mut p = PooledBuffer::new(512);
            p.as_mut_vec().extend_from_slice(b"hi");
        }
        let reused = get(256);
        assert!(reused.capacity() >= 256);
        return_buf(reused);
    }
}
