//! Compare the portable server with a two-worker Hyper server on loopback.
use hyper_util::rt::TokioIo;
use product_os_http_body::BodyExt;
use product_os_router::{
    flow_impl::{performance::portable_server::PortableServer, Router},
    shared::Body,
};
use std::time::{Duration, Instant};
use tokio::net::TcpStream;
use tower::ServiceExt;

fn main() {
    let mode = std::env::var("SERVER_MODE").unwrap_or_else(|_| "hyper".into());
    assert!(matches!(mode.as_str(), "hyper" | "portable" | "uring"));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    std::thread::spawn(move || {
        let mut router = Router::new();
        router.add_get("/static", || async { "hello" });
        if mode == "uring" {
            #[cfg(feature = "flow_perf_native")]
            product_os_router::flow_impl::performance::io_uring::IoUringServer::with_workers(2)
                .run(address, router)
                .unwrap();
            #[cfg(not(feature = "flow_perf_native"))]
            panic!("uring mode requires flow_perf_native");
        } else if mode == "portable" {
            PortableServer::with_workers(2)
                .run(address, router)
                .unwrap();
        } else {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    let listener = tokio::net::TcpListener::bind(address).await.unwrap();
                    loop {
                        let (stream, _) = listener.accept().await.unwrap();
                        let router = router.clone();
                        tokio::spawn(async move {
                            let service = hyper::service::service_fn(
                                move |request: hyper::Request<hyper::body::Incoming>| {
                                    let router = router.clone();
                                    async move {
                                        router.oneshot(request.map(Body::from_send_body)).await
                                    }
                                },
                            );
                            let _ = hyper::server::conn::http1::Builder::new()
                                .serve_connection(TokioIo::new(stream), service)
                                .await;
                        });
                    }
                });
        }
    });
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            let mut ready = false;
            for _ in 0..500 {
                if TcpStream::connect(address).await.is_ok() {
                    ready = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert!(ready, "server did not start");
            let iterations = std::env::var("BENCH_ITERATIONS")
                .ok()
                .and_then(|n| n.parse::<usize>().ok())
                .filter(|n| *n > 0)
                .unwrap_or(2_000);
            println!("concurrency,requests_per_second,p99_us");
            for workers in [1, 8] {
                let start = Instant::now();
                let tasks: Vec<_> = (0..workers)
                    .map(|_| {
                        tokio::spawn(async move {
                            let stream = tokio::time::timeout(
                                Duration::from_secs(5),
                                TcpStream::connect(address),
                            )
                            .await
                            .expect("connect timed out")
                            .unwrap();
                            stream.set_nodelay(true).unwrap();
                            let (mut sender, connection) =
                                hyper::client::conn::http1::handshake(TokioIo::new(stream))
                                    .await
                                    .unwrap();
                            tokio::spawn(async move {
                                let _ = connection.await;
                            });
                            let mut times = Vec::with_capacity(iterations);
                            for _ in 0..iterations {
                                let request = hyper::Request::builder()
                                    .uri("/static")
                                    .header("host", "localhost")
                                    .body(Body::empty())
                                    .unwrap();
                                let start = Instant::now();
                                let response = tokio::time::timeout(
                                    Duration::from_secs(5),
                                    sender.send_request(request),
                                )
                                .await
                                .expect("request timed out")
                                .unwrap();
                                assert_eq!(response.status(), 200);
                                let _ = response.into_body().collect().await.unwrap();
                                times.push(start.elapsed().as_micros());
                            }
                            times
                        })
                    })
                    .collect();
                let mut times = Vec::with_capacity(workers * iterations);
                for task in tasks {
                    times.extend(task.await.unwrap());
                }
                let elapsed = start.elapsed().as_secs_f64();
                times.sort_unstable();
                println!(
                    "{workers},{:.0},{}",
                    times.len() as f64 / elapsed,
                    times[(times.len() - 1) * 99 / 100]
                );
            }
        });
}
