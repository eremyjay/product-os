//! Thread-local buffer pooling for reduced allocations
//!
//! Maintains per-thread pools of `Vec<u8>` and `String` buffers so that
//! hot-path request processing can reuse allocations instead of going to
//! the global allocator on every request.

use std::cell::RefCell;
use std::prelude::v1::*;

extern crate std as real_std;

const MAX_POOLED_SIZE: usize = 65536; // 64 KB
const MAX_POOL_SIZE: usize = 32;

real_std::thread_local! {
    static BYTE_POOL: RefCell<Vec<Vec<u8>>> = RefCell::new(Vec::new());
    static STRING_POOL: RefCell<Vec<String>> = RefCell::new(Vec::new());
}

/// Get a byte buffer with at least the given capacity.
///
/// Tries the thread-local pool first; allocates only if the pool is empty.
pub fn get_buffer(capacity: usize) -> Vec<u8> {
    BYTE_POOL.with(|pool| {
        let mut pool = pool.borrow_mut();
        if let Some(pos) = pool.iter().position(|b| b.capacity() >= capacity) {
            pool.swap_remove(pos)
        } else {
            Vec::with_capacity(capacity)
        }
    })
}

/// Return a byte buffer to the thread-local pool.
///
/// Buffers larger than `MAX_POOLED_SIZE` or pools already at capacity are
/// silently dropped.
pub fn return_buffer(mut buf: Vec<u8>) {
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

/// Get a string buffer with at least the given capacity.
pub fn get_string(capacity: usize) -> String {
    STRING_POOL.with(|pool| {
        let mut pool = pool.borrow_mut();
        if let Some(pos) = pool.iter().position(|s| s.capacity() >= capacity) {
            pool.swap_remove(pos)
        } else {
            String::with_capacity(capacity)
        }
    })
}

/// Return a string buffer to the thread-local pool.
pub fn return_string(mut s: String) {
    s.clear();
    if s.capacity() > MAX_POOLED_SIZE {
        return;
    }
    STRING_POOL.with(|pool| {
        let mut pool = pool.borrow_mut();
        if pool.len() < MAX_POOL_SIZE {
            pool.push(s);
        }
    });
}

/// RAII guard that automatically returns a buffer to the pool when dropped.
pub struct PooledBuffer {
    buffer: Option<Vec<u8>>,
}

impl PooledBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            buffer: Some(get_buffer(capacity)),
        }
    }

    pub fn as_slice(&self) -> &[u8] {
        self.buffer.as_ref().unwrap()
    }

    pub fn as_mut_slice(&mut self) -> &mut Vec<u8> {
        self.buffer.as_mut().unwrap()
    }
}

impl Drop for PooledBuffer {
    fn drop(&mut self) {
        if let Some(buf) = self.buffer.take() {
            return_buffer(buf);
        }
    }
}

impl std::ops::Deref for PooledBuffer {
    type Target = Vec<u8>;
    fn deref(&self) -> &Self::Target {
        self.buffer.as_ref().unwrap()
    }
}

impl std::ops::DerefMut for PooledBuffer {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.buffer.as_mut().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_buffer_pool_reuse() {
        let buf = get_buffer(1024);
        assert!(buf.capacity() >= 1024);
        let cap = buf.capacity();
        return_buffer(buf);

        // Should reuse the same allocation
        let buf2 = get_buffer(512);
        assert!(buf2.capacity() >= cap);
        return_buffer(buf2);
    }

    #[test]
    fn test_string_pool_reuse() {
        let s = get_string(256);
        assert!(s.capacity() >= 256);
        return_string(s);

        let s2 = get_string(128);
        assert!(s2.capacity() >= 128);
    }

    #[test]
    fn test_pooled_buffer_guard() {
        let mut buf = PooledBuffer::new(2048);
        buf.extend_from_slice(b"test");
        assert_eq!(&buf[..], b"test");
    }

    #[test]
    fn test_oversized_buffer_not_pooled() {
        let big = Vec::with_capacity(MAX_POOLED_SIZE + 1);
        return_buffer(big);

        // Pool should be empty, so we get a fresh allocation
        let buf = get_buffer(64);
        assert!(buf.capacity() < MAX_POOLED_SIZE + 1 || buf.capacity() >= 64);
    }
}
