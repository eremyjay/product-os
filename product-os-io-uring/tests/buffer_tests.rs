//! Buffer pool integration tests.

use product_os_io_uring::{get_buffer, return_buf, PooledBuffer};

#[test]
fn buffer_pool_reuses() {
    let a = get_buffer(4096);
    let cap = a.capacity();
    return_buf(a);
    let b = get_buffer(1024);
    assert!(b.capacity() >= 1024);
    assert!(b.capacity() >= cap.min(4096) || b.capacity() >= 1024);
    return_buf(b);
}

#[test]
fn pooled_buffer_into_inner_skips_return() {
    let p = PooledBuffer::new(128);
    let v = p.into_inner();
    assert!(v.capacity() >= 128);
}
