//! Criterion benches for the userspace buffer pool.

use criterion::{criterion_group, criterion_main, Criterion};
use product_os_io_uring::{get_buffer, return_buf};

fn buffer_pool_get_return(c: &mut Criterion) {
    c.bench_function("buffer_pool_get_return", |b| {
        b.iter(|| {
            let buf = get_buffer(1024);
            return_buf(buf);
        });
    });
}

fn buffer_pool_vs_alloc(c: &mut Criterion) {
    c.bench_function("buffer_fresh_alloc", |b| {
        b.iter(|| {
            let buf = Vec::<u8>::with_capacity(1024);
            std::hint::black_box(buf);
        });
    });
}

criterion_group!(benches, buffer_pool_get_return, buffer_pool_vs_alloc);
criterion_main!(benches);
