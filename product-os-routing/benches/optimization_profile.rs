//! Profile shared routes with application state and default response headers.
use product_os_http_body::BodyExt;
use product_os_routing::shared::{Body, Path, RequestBuilder};
use product_os_routing::ProductOSRouter;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::Instant,
};
use tower::ServiceExt;

struct MeasuredAllocator;
static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);
static LIVE_BYTES: AtomicUsize = AtomicUsize::new(0);
static PEAK_BYTES: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for MeasuredAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            ALLOCATIONS.fetch_add(1, Relaxed);
            let live = LIVE_BYTES.fetch_add(layout.size(), Relaxed) + layout.size();
            PEAK_BYTES.fetch_max(live, Relaxed);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        LIVE_BYTES.fetch_sub(layout.size(), Relaxed);
    }
}

#[global_allocator]
static ALLOCATOR: MeasuredAllocator = MeasuredAllocator;

async fn parameter(Path(id): Path<u64>) -> String {
    id.to_string()
}

fn main() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let state = (0..8)
        .map(|i| format!("configuration-{i}"))
        .collect::<Vec<_>>();
    let mut router = ProductOSRouter::new_with_state(state);
    for (name, value) in [
        ("x-service", "profile"),
        ("x-version", "1"),
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
    ] {
        router.add_default_header(name, value);
    }
    router.add_get("/static", || async { "hello" });
    router.add_get("/items/:id", parameter);
    router.add_get("/files/*rest", || async { "file" });
    let app = router.into_service();
    let iterations = std::env::var("BENCH_ITERATIONS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(10_000);

    println!(
        "workload,requests_per_second,p95_ns,p99_ns,allocations_per_request,peak_extra_heap_bytes"
    );
    runtime.block_on(async {
        for (label, method, path) in [
            ("static", "GET", "/static"),
            ("parameter", "GET", "/items/42"),
            ("wildcard", "GET", "/files/a/b/c"),
            ("not_found", "GET", "/missing"),
            ("method_mismatch", "POST", "/static"),
            ("head", "HEAD", "/static"),
        ] {
            let request = || {
                RequestBuilder::new()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .unwrap()
            };
            for _ in 0..100 {
                let response = app.clone().oneshot(request()).await.unwrap();
                let _ = response.into_body().collect().await.unwrap();
            }
            let mut times = Vec::with_capacity(iterations);
            let initial_live = LIVE_BYTES.load(Relaxed);
            PEAK_BYTES.store(initial_live, Relaxed);
            let initial_allocations = ALLOCATIONS.load(Relaxed);
            let start = Instant::now();
            for _ in 0..iterations {
                let sample = Instant::now();
                let response = app.clone().oneshot(request()).await.unwrap();
                let _ = response.into_body().collect().await.unwrap();
                times.push(sample.elapsed().as_nanos());
            }
            let elapsed = start.elapsed().as_secs_f64();
            let allocations = ALLOCATIONS.load(Relaxed) - initial_allocations;
            let peak = PEAK_BYTES.load(Relaxed).saturating_sub(initial_live);
            times.sort_unstable();
            println!(
                "{label},{:.0},{},{},{:.2},{peak}",
                iterations as f64 / elapsed,
                times[(iterations - 1) * 95 / 100],
                times[(iterations - 1) * 99 / 100],
                allocations as f64 / iterations as f64
            );
        }
    });
}
