//! Performance benchmarks for the Flow framework

#[cfg(feature = "framework_flow")]
use criterion::{black_box, criterion_group, criterion_main, Criterion};

#[cfg(feature = "framework_flow")]
mod flow_benches {
    use super::*;
    use product_os_router::flow_impl::core::RadixTree;
    use product_os_router::flow_impl::performance::buffer_pool;
    use product_os_router::flow_impl::performance::simd;
    use product_os_router::Method;

    pub fn radix_tree_static_lookup(c: &mut Criterion) {
        let mut tree = RadixTree::new();
        tree.insert_with_method("/api/users", Method::GET, 1u32);
        tree.insert_with_method("/api/users", Method::POST, 2u32);
        tree.insert_with_method("/api/posts", Method::GET, 3u32);
        tree.insert_with_method("/api/settings", Method::GET, 4u32);

        c.bench_function("radix_tree_static_GET", |b| {
            b.iter(|| {
                let _ = black_box(tree.lookup_with_method("/api/users", &Method::GET));
            });
        });
    }

    pub fn radix_tree_param_lookup(c: &mut Criterion) {
        let mut tree = RadixTree::new();
        tree.insert_with_method("/api/users/{id}", Method::GET, 1u32);
        tree.insert_with_method("/api/users/{id}/posts/{post_id}", Method::GET, 2u32);

        c.bench_function("radix_tree_param_lookup", |b| {
            b.iter(|| {
                let _ = black_box(tree.lookup_with_method("/api/users/42", &Method::GET));
            });
        });
    }

    pub fn radix_tree_many_routes(c: &mut Criterion) {
        let mut tree = RadixTree::new();
        for i in 0..200 {
            tree.insert_with_method(&format!("/api/resource{}", i), Method::GET, i);
        }

        c.bench_function("radix_tree_200_routes_lookup", |b| {
            b.iter(|| {
                let _ = black_box(tree.lookup_with_method("/api/resource150", &Method::GET));
            });
        });
    }

    pub fn simd_find_byte(c: &mut Criterion) {
        let data = b"/api/v1/users/42/posts/100/comments";
        c.bench_function("simd_find_byte", |b| {
            b.iter(|| {
                let _ = black_box(simd::find_byte(data, b'/'));
            });
        });
    }

    pub fn buffer_pool_get_return(c: &mut Criterion) {
        c.bench_function("buffer_pool_get_return", |b| {
            b.iter(|| {
                let buf = buffer_pool::get_buffer(1024);
                black_box(&buf);
                buffer_pool::return_buffer(buf);
            });
        });
    }

    pub fn buffer_pool_vs_alloc(c: &mut Criterion) {
        c.bench_function("raw_vec_alloc", |b| {
            b.iter(|| {
                let buf = Vec::<u8>::with_capacity(1024);
                black_box(&buf);
                drop(buf);
            });
        });
    }
}

#[cfg(feature = "framework_flow")]
criterion_group!(
    benches,
    flow_benches::radix_tree_static_lookup,
    flow_benches::radix_tree_param_lookup,
    flow_benches::radix_tree_many_routes,
    flow_benches::simd_find_byte,
    flow_benches::buffer_pool_get_return,
    flow_benches::buffer_pool_vs_alloc,
);

#[cfg(feature = "framework_flow")]
criterion_main!(benches);

#[cfg(not(feature = "framework_flow"))]
fn main() {
    eprintln!("Benchmarks require the `framework_flow` feature");
}
