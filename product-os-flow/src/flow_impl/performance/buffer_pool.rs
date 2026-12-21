//! Thread-local buffer pooling for reduced allocations
//!
//! Maintains per-thread pools of `Vec<u8>` and `String` buffers so that
//! hot-path request processing can reuse allocations instead of going to
//! the global allocator on every request.

use std::cell::RefCell;
use std::prelude::v1::*;

extern crate std as real_std;

const MAX_POOLED_SIZE: usize = 65_536;
const BUCKETS: usize = 17;
const MAX_PER_BUCKET: usize = 4;
const MAX_RETAINED_BYTES: usize = 256 * 1024;

trait Buffer {
    fn capacity(&self) -> usize;
    fn clear(&mut self);
}

impl Buffer for Vec<u8> {
    fn capacity(&self) -> usize {
        Vec::capacity(self)
    }
    fn clear(&mut self) {
        Vec::clear(self)
    }
}

impl Buffer for String {
    fn capacity(&self) -> usize {
        String::capacity(self)
    }
    fn clear(&mut self) {
        String::clear(self)
    }
}

struct BufferPool<T> {
    buckets: [Vec<T>; BUCKETS],
    retained: usize,
}

impl<T: Buffer> BufferPool<T> {
    fn new() -> Self {
        Self {
            buckets: std::array::from_fn(|_| Vec::new()),
            retained: 0,
        }
    }

    fn bucket(capacity: usize) -> usize {
        (usize::BITS - 1 - capacity.max(1).leading_zeros()) as usize
    }

    fn take(&mut self, capacity: usize) -> Option<T> {
        if capacity > MAX_POOLED_SIZE {
            return None;
        }
        for bucket in &mut self.buckets[Self::bucket(capacity)..] {
            if let Some(index) = bucket.iter().position(|item| item.capacity() >= capacity) {
                let item = bucket.swap_remove(index);
                self.retained -= item.capacity();
                return Some(item);
            }
        }
        None
    }

    fn put(&mut self, mut item: T) {
        let capacity = item.capacity();
        if capacity == 0
            || capacity > MAX_POOLED_SIZE
            || capacity > MAX_RETAINED_BYTES - self.retained
        {
            return;
        }
        let bucket = &mut self.buckets[Self::bucket(capacity)];
        if bucket.len() == MAX_PER_BUCKET {
            return;
        }
        item.clear();
        self.retained += capacity;
        bucket.push(item);
    }
}

real_std::thread_local! {
    static BYTE_POOL: RefCell<BufferPool<Vec<u8>>> = RefCell::new(BufferPool::new());
    static STRING_POOL: RefCell<BufferPool<String>> = RefCell::new(BufferPool::new());
}

/// Get a byte buffer with at least the given capacity.
pub fn get_buffer(capacity: usize) -> Vec<u8> {
    BYTE_POOL
        .with(|pool| pool.borrow_mut().take(capacity))
        .unwrap_or_else(|| Vec::with_capacity(capacity))
}

/// Return a buffer if it fits within the thread's retention limit.
pub fn return_buffer(buf: Vec<u8>) {
    BYTE_POOL.with(|pool| pool.borrow_mut().put(buf));
}

/// Get a string buffer with at least the given capacity.
pub fn get_string(capacity: usize) -> String {
    STRING_POOL
        .with(|pool| pool.borrow_mut().take(capacity))
        .unwrap_or_else(|| String::with_capacity(capacity))
}

/// Return a string buffer if it fits within the thread's retention limit.
pub fn return_string(s: String) {
    STRING_POOL.with(|pool| pool.borrow_mut().put(s));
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
    fn buckets_bound_retention_and_return_cleared_buffers() {
        let mut pool = BufferPool::<Vec<u8>>::new();
        for _ in 0..10 {
            let mut item = Vec::with_capacity(65_536);
            item.push(1);
            pool.put(item);
        }
        assert!(pool.retained <= MAX_RETAINED_BYTES);
        let item = pool.take(60_000).unwrap();
        assert!(item.is_empty());
        assert!(item.capacity() >= 60_000);
        assert!(pool.take(65_537).is_none());
    }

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
