//! Persistent HTTP/1 profiling for the selected backend.
use product_os_log_trace::LogTrace;
use product_os_router::{shared::Path, ProductOSRouter};
use product_os_server::ServerShutdown;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    io::Write,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
    sync::Arc,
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

const DRAIN_CLIENTS: usize = 8;
const DRAIN_WORK: Duration = Duration::from_millis(25);

async fn request(stream: &mut BufReader<TcpStream>, path: &str) {
    let request = format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n");
    stream
        .get_mut()
        .write_all(request.as_bytes())
        .await
        .unwrap();
    let mut line = String::new();
    assert!(stream.read_line(&mut line).await.unwrap() > 0);
    assert!(line.starts_with("HTTP/1.1 200"), "{line}");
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
    let expected = match path {
        "/static" => b"hello".as_slice(),
        "/items/42" => b"42".as_slice(),
        "/drain" => b"drained".as_slice(),
        _ => panic!("unexpected profile path {path}"),
    };
    assert_eq!(body, expected);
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
        let drain_started = Arc::new(AtomicUsize::new(0));
        let drain_signal = Arc::new(tokio::sync::Notify::new());
        router.add_get("/drain", {
            let drain_started = drain_started.clone();
            let drain_signal = drain_signal.clone();
            move || {
                let drain_started = drain_started.clone();
                let drain_signal = drain_signal.clone();
                async move {
                    if drain_started.fetch_add(1, Relaxed) + 1 == DRAIN_CLIENTS {
                        drain_signal.notify_one();
                    }
                    tokio::time::sleep(DRAIN_WORK).await;
                    "drained"
                }
            }
        });
        let shutdown = ServerShutdown::new(Duration::from_secs(5));
        #[cfg(all(
            feature = "framework-flow",
            not(feature = "framework-axum")
        ))]
        let server = tokio::spawn(product_os_server::create_flow_http_service_with_shutdown(
            address, match router { ProductOSRouter::Flow(router) => router }, false, LogTrace::noop(), Some(shutdown.clone()),
        ));
        #[cfg(feature = "framework-axum")]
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
        let duration = std::env::var("BENCH_DURATION_SECS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|seconds| *seconds > 0)
            .map(Duration::from_secs);
        let mut raw = std::env::var_os("BENCH_RAW_OUTPUT").map(|path| {
            let mut file = std::fs::File::create(path).expect("create raw latency output");
            writeln!(file, "workload,concurrency,sample,latency_us").unwrap();
            file
        });
        println!("workload,concurrency,requests,elapsed_s,requests_per_second,p95_us,p99_us,process_allocations_per_request");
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
                        let mut times = Vec::new();
                        while duration.is_some_and(|duration| start.elapsed() < duration)
                            || (duration.is_none() && times.len() < iterations)
                        {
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
                println!("{label},{concurrency},{count},{elapsed:.6},{:.0},{},{},{:.2}",
                    count as f64 / elapsed, times[(count - 1) * 95 / 100],
                    times[(count - 1) * 99 / 100], allocations as f64 / count as f64);
                if let Some(raw) = &mut raw {
                    for (sample, latency_us) in times.iter().enumerate() {
                        writeln!(raw, "{label},{concurrency},{sample},{latency_us}").unwrap();
                    }
                }
            }
        }
        let mut draining = Vec::with_capacity(DRAIN_CLIENTS);
        for _ in 0..DRAIN_CLIENTS {
            let mut stream = BufReader::new(TcpStream::connect(address).await.unwrap());
            draining.push(tokio::spawn(async move {
                request(&mut stream, "/drain").await;
            }));
        }
        tokio::time::timeout(Duration::from_secs(5), drain_signal.notified())
            .await
            .expect("all drain handlers should start before shutdown");
        let drain_start = Instant::now();
        shutdown.request();
        for request in draining {
            request.await.unwrap();
        }
        server.await.unwrap().unwrap();
        eprintln!(
            "shutdown_drain,active_at_request={DRAIN_CLIENTS},completed={DRAIN_CLIENTS},elapsed_us={}",
            drain_start.elapsed().as_micros()
        );
    });
}
