//! Persistent HTTP/1 profiling for the selected backend.
use product_os_log_trace::LogTrace;
use product_os_routing::{shared::Path, ProductOSRouter};
use product_os_server::ServerShutdown;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    time::{Duration, Instant},
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

struct MeasuredAllocator;
static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for MeasuredAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            ALLOCATIONS.fetch_add(1, Relaxed);
        }
        ptr
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
    }
}

#[global_allocator]
static ALLOCATOR: MeasuredAllocator = MeasuredAllocator;

async fn parameter(Path(id): Path<u64>) -> String {
    id.to_string()
}

async fn request(stream: &mut BufReader<TcpStream>, path: &str) {
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n");
    stream
        .get_mut()
        .write_all(request.as_bytes())
        .await
        .unwrap();
    let mut line = String::new();
    let mut length = None;
    loop {
        line.clear();
        assert!(stream.read_line(&mut line).await.unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = Some(value.trim().parse::<usize>().unwrap());
            }
        }
    }
    let mut body = vec![0; length.expect("profile responses need content-length")];
    stream.read_exact(&mut body).await.unwrap();
}

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        drop(listener);
        let mut router = ProductOSRouter::new_with_state(
            (0..8).map(|i| format!("configuration-{i}")).collect::<Vec<_>>(),
        );
        router.add_default_header("x-service", "profile");
        router.add_default_header("x-version", "1");
        router.add_get("/static", || async { "hello" });
        router.add_get("/items/:id", parameter);
        let shutdown = ServerShutdown::new(Duration::from_secs(5));
        #[cfg(all(feature = "framework_flow", not(feature = "framework_axum")))]
        let server = tokio::spawn(product_os_flow::server::create_flow_http_service_with_shutdown(
            address, match router { ProductOSRouter::Flow(router) => router }, false, LogTrace::noop(), Some(shutdown.clone()),
        ));
        #[cfg(feature = "framework_axum")]
        let server = tokio::spawn(product_os_server::create_http_tokio_service_with_shutdown(
            address, router.into_axum_router(), false, LogTrace::noop(), Some(shutdown.clone()),
        ));
        let mut connected = None;
        for _ in 0..200 {
            if let Ok(stream) = TcpStream::connect(address).await {
                connected = Some(stream);
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        drop(connected.expect("server did not start"));
        let iterations = std::env::var("BENCH_ITERATIONS")
            .ok().and_then(|v| v.parse::<usize>().ok()).filter(|n| *n > 0).unwrap_or(10_000);
        println!("workload,concurrency,requests_per_second,p95_us,p99_us,process_allocations_per_request");
        for (label, path) in [("static", "/static"), ("parameter", "/items/42")] {
            for concurrency in [1usize, 8] {
                let mut streams = Vec::new();
                for _ in 0..concurrency {
                    let mut stream = BufReader::new(TcpStream::connect(address).await.unwrap());
                    stream.get_mut().set_nodelay(true).unwrap();
                    for _ in 0..100 {
                        request(&mut stream, path).await;
                    }
                    streams.push(stream);
                }
                let initial_allocations = ALLOCATIONS.load(Relaxed);
                let start = Instant::now();
                let mut tasks = Vec::new();
                for mut stream in streams {
                    tasks.push(tokio::spawn(async move {
                        let mut times = Vec::with_capacity(iterations);
                        for _ in 0..iterations {
                            let start = Instant::now();
                            request(&mut stream, path).await;
                            times.push(start.elapsed().as_micros());
                        }
                        times
                    }));
                }
                let mut times = Vec::with_capacity(iterations * concurrency);
                for task in tasks {
                    times.extend(task.await.unwrap());
                }
                let elapsed = start.elapsed().as_secs_f64();
                let allocations = ALLOCATIONS.load(Relaxed) - initial_allocations;
                times.sort_unstable();
                let count = times.len();
                println!("{label},{concurrency},{:.0},{},{},{:.2}",
                    count as f64 / elapsed, times[(count - 1) * 95 / 100],
                    times[(count - 1) * 99 / 100], allocations as f64 / count as f64);
            }
        }
        shutdown.request();
        server.await.unwrap().unwrap();
    });
}
