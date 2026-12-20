//! Measure shared middleware readiness under concurrent requests.
use product_os_routing::{shared, ProductOSRouter};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering::Relaxed},
        Arc,
    },
    task::{Context, Poll},
    time::Instant,
};
use tower::{Layer, Service, ServiceExt};

#[derive(Clone)]
struct ReadyLayer {
    pending: bool,
    polls: Arc<AtomicUsize>,
}
#[derive(Clone)]
struct ReadyService<S> {
    inner: S,
    pending: bool,
    yielded: bool,
    polls: Arc<AtomicUsize>,
}
impl<S> Layer<S> for ReadyLayer {
    type Service = ReadyService<S>;
    fn layer(&self, inner: S) -> Self::Service {
        ReadyService {
            inner,
            pending: self.pending,
            yielded: false,
            polls: self.polls.clone(),
        }
    }
}
impl<S: Service<shared::Request>> Service<shared::Request> for ReadyService<S> {
    type Response = S::Response;
    type Error = S::Error;
    type Future = S::Future;
    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.polls.fetch_add(1, Relaxed);
        if self.pending && !self.yielded {
            self.yielded = true;
            cx.waker().wake_by_ref();
            return Poll::Pending;
        }
        self.inner.poll_ready(cx)
    }
    fn call(&mut self, request: shared::Request) -> Self::Future {
        self.yielded = false;
        self.inner.call(request)
    }
}

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        println!("layers,pending,workers,requests_per_second,p99_ns,readiness_polls");
        for layers in [0, 1, 4] {
            for pending in [false, true] {
                for workers in [1, 8, 32] {
                    let polls = Arc::new(AtomicUsize::new(0));
                    let mut router = ProductOSRouter::new();
                    router.add_get("/", || async { "ok" });
                    for _ in 0..layers {
                        router.add_middleware(ReadyLayer {
                            pending,
                            polls: polls.clone(),
                        });
                    }
                    let service = router.into_service();
                    let start = Instant::now();
                    let tasks: Vec<_> = (0..workers)
                        .map(|_| {
                            let service = service.clone();
                            tokio::spawn(async move {
                                let mut times = Vec::with_capacity(2_000);
                                for _ in 0..2_000 {
                                    let request = shared::RequestBuilder::new()
                                        .uri("/")
                                        .body(shared::Body::empty())
                                        .unwrap();
                                    let start = Instant::now();
                                    let response = service.clone().oneshot(request).await.unwrap();
                                    std::hint::black_box(response);
                                    times.push(start.elapsed().as_nanos());
                                }
                                times
                            })
                        })
                        .collect();
                    let mut times = Vec::with_capacity(workers * 2_000);
                    for task in tasks {
                        times.extend(task.await.unwrap());
                    }
                    let elapsed = start.elapsed().as_secs_f64();
                    times.sort_unstable();
                    println!(
                        "{layers},{pending},{workers},{:.0},{},{}",
                        times.len() as f64 / elapsed,
                        times[(times.len() - 1) * 99 / 100],
                        polls.load(Relaxed)
                    );
                }
            }
        }
    });
}
