//! Comparable in-process measurements. Run with one framework selected.
use product_os_http_body::BodyExt;
use product_os_router::shared::{Body, Path, RequestBuilder, Response};
use product_os_router::ProductOSRouter;
use std::time::Instant;
use tower::ServiceExt;

async fn parameter(Path(id): Path<u64>) -> String {
    id.to_string()
}

fn main() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut router = ProductOSRouter::new();
    router.add_shared_middleware(tower::util::MapResponseLayer::new(
        |mut response: Response| {
            response
                .headers_mut()
                .insert("x-bench", "1".parse().unwrap());
            response
        },
    ));
    router.add_get("/static", || async { "hello" });
    router.add_get("/items/:id", parameter);
    router.add_get("/stream", || async {
        let chunks = (0..32).map(|_| {
            Ok::<_, std::io::Error>(product_os_router::Bytes::from_static(
                b"streamed response chunk",
            ))
        });
        Response::new(Body::from_stream(futures::stream::iter(chunks)))
    });
    let app = router.into_service();
    let iterations = std::env::var("BENCH_ITERATIONS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n > 0)
        .unwrap_or(10_000);

    println!("path,requests_per_second,p95_ns,p99_ns");
    runtime.block_on(async {
        for path in ["/static", "/items/42", "/missing", "/stream"] {
            let request = || RequestBuilder::new().uri(path).body(Body::empty()).unwrap();
            for _ in 0..100 {
                let response = app.clone().oneshot(request()).await.unwrap();
                let _ = response.into_body().collect().await.unwrap();
            }
            let mut times = Vec::with_capacity(iterations);
            let start = Instant::now();
            for _ in 0..iterations {
                let sample = Instant::now();
                let response = app.clone().oneshot(request()).await.unwrap();
                let _ = response.into_body().collect().await.unwrap();
                times.push(sample.elapsed().as_nanos());
            }
            let elapsed = start.elapsed().as_secs_f64();
            times.sort_unstable();
            println!(
                "{path},{:.0},{},{}",
                iterations as f64 / elapsed,
                times[(iterations - 1) * 95 / 100],
                times[(iterations - 1) * 99 / 100]
            );
        }
    });
}
