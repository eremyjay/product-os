//! Compare the existing tree with a static index and preformatted Allow values.
use product_os_router::{flow_impl::core::RadixTree, shared::Method};
use rustc_hash::FxHashMap;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};

struct MeasuredAllocator;
static LIVE: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for MeasuredAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            LIVE.fetch_add(layout.size(), Relaxed);
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE.fetch_sub(layout.size(), Relaxed);
    }
}
#[global_allocator]
static ALLOCATOR: MeasuredAllocator = MeasuredAllocator;

fn measure(label: &str, count: usize, mut f: impl FnMut(usize)) {
    let start = Instant::now();
    for i in 0..count {
        f(black_box(i));
    }
    println!(
        "{label},{count},{:.2}",
        start.elapsed().as_nanos() as f64 / count as f64
    );
}

fn main() {
    println!("measurement,iterations,ns_per_operation");
    for size in [100usize, 10_000] {
        let paths: Vec<_> = (0..size)
            .map(|i| format!("/api/v1/group/{i}/details"))
            .collect();
        let initial_tree = LIVE.load(Relaxed);
        let mut tree = RadixTree::new();
        let start = Instant::now();
        for (i, path) in paths.iter().enumerate() {
            tree.insert(path, i);
        }
        eprintln!(
            "router size={size} registration_ns={} heap_bytes={}",
            start.elapsed().as_nanos(),
            LIVE.load(Relaxed) - initial_tree
        );
        let initial = LIVE.load(Relaxed);
        let start = Instant::now();
        let index: FxHashMap<&str, usize> = paths
            .iter()
            .enumerate()
            .map(|(i, p)| (p.as_str(), i))
            .collect();
        eprintln!(
            "index size={size} registration_ns={} extra_heap_bytes={}",
            start.elapsed().as_nanos(),
            LIVE.load(Relaxed) - initial
        );
        measure(&format!("router_repeated_{size}"), 500_000, |_| {
            black_box(tree.lookup_with_method_shared(black_box(&paths[size / 2]), &Method::GET));
        });
        measure(&format!("index_repeated_{size}"), 500_000, |_| {
            black_box(index.get(black_box(paths[size / 2].as_str())));
        });
        measure(&format!("router_mixed_{size}"), 500_000, |i| {
            let index = i.wrapping_mul(7919) % size;
            black_box(tree.lookup_with_method_shared(black_box(&paths[index]), &Method::GET));
        });
        measure(&format!("index_mixed_{size}"), 500_000, |i| {
            let position = i.wrapping_mul(7919) % size;
            black_box(index.get(black_box(paths[position].as_str())));
        });
    }
    for methods in [1usize, 5] {
        let mut tree = RadixTree::new();
        for method in [
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ]
        .into_iter()
        .take(methods)
        {
            tree.insert_with_method("/items", method, ());
        }
        let mut names: Vec<_> = tree
            .methods_for_path("/items")
            .unwrap()
            .iter()
            .map(|method| method.to_http_method().as_str().to_owned())
            .collect();
        names.sort();
        let cached = names.join(", ");
        measure(&format!("allow_format_{methods}"), 500_000, |_| {
            let mut names: Vec<_> = tree
                .methods_for_path(black_box("/items"))
                .unwrap()
                .iter()
                .map(|method| method.to_http_method().as_str().to_owned())
                .collect();
            names.sort();
            black_box(names.join(", "));
        });
        measure(&format!("allow_cached_{methods}"), 500_000, |_| {
            black_box(black_box(&cached).clone());
        });
    }
}
