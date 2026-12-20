//! Measure existing buffer and byte helpers against straightforward alternatives.
use product_os_router::flow_impl::performance::{buffer_pool, simd};
use std::{hint::black_box, time::Instant};

fn measure(label: &str, count: usize, mut f: impl FnMut()) {
    let start = Instant::now();
    for _ in 0..count {
        f();
    }
    println!(
        "{label},{count},{:.2}",
        start.elapsed().as_nanos() as f64 / count as f64
    );
}

fn main() {
    println!("measurement,iterations,ns_per_operation");
    for size in [160usize, 4096, 65536] {
        let input = vec![b'x'; size];
        measure(&format!("allocate_copy_{size}"), 50_000, || {
            let buffer = black_box(&input).to_vec();
            black_box(buffer);
        });
        measure(&format!("pool_copy_{size}"), 50_000, || {
            let mut buffer = buffer_pool::get_buffer(size);
            buffer.extend_from_slice(black_box(&input));
            black_box(&buffer);
            buffer_pool::return_buffer(buffer);
        });
    }
    for size in [32usize, 1024] {
        let path = "/segment".repeat(size / 8);
        measure(&format!("iterator_separators_{size}"), 100_000, || {
            let positions: Vec<_> = black_box(path.as_bytes())
                .iter()
                .enumerate()
                .filter_map(|(i, byte)| (*byte == b'/').then_some(i))
                .collect();
            black_box(positions);
        });
        measure(&format!("helper_separators_{size}"), 100_000, || {
            black_box(simd::find_path_separators(black_box(path.as_bytes())));
        });
    }
}
