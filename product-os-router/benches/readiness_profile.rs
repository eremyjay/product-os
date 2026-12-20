//! Separate mutex acquisition, readiness and call time in Flow's shared-service pattern.
use futures_util::lock::Mutex;
use std::{
    future::{poll_fn, Future, Ready},
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::time::Sleep;
use tower::Service;

struct Probe {
    mode: &'static str,
    yielded: bool,
    timer: Option<Pin<Box<Sleep>>>,
}

impl Service<()> for Probe {
    type Response = ();
    type Error = std::convert::Infallible;
    type Future = Ready<Result<(), Self::Error>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        match self.mode {
            "yield" if !self.yielded => {
                self.yielded = true;
                cx.waker().wake_by_ref();
                Poll::Pending
            }
            "timer" => {
                let timer = self
                    .timer
                    .get_or_insert_with(|| Box::pin(tokio::time::sleep(Duration::from_micros(50))));
                timer.as_mut().poll(cx).map(Ok)
            }
            _ => Poll::Ready(Ok(())),
        }
    }

    fn call(&mut self, _: ()) -> Self::Future {
        self.yielded = false;
        self.timer = None;
        std::future::ready(Ok(()))
    }
}

fn percentile(values: &mut [u64]) -> u64 {
    values.sort_unstable();
    values[(values.len() - 1) * 99 / 100]
}

fn main() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            println!("strategy,mode,workers,requests_per_second,lock_mean_ns,lock_p99_ns,ready_mean_ns,ready_p99_ns,call_mean_ns,total_p99_ns");
            for strategy in ["shared", "independent"] {
            for mode in ["immediate", "yield", "timer"] {
                for workers in [1usize, 8, 32] {
                    let iterations = if mode == "timer" { 100 } else { 2_000 };
                    let service = Arc::new(Mutex::new(Probe {
                        mode,
                        yielded: false,
                        timer: None,
                    }));
                    let start = Instant::now();
                    let tasks: Vec<_> = (0..workers)
                        .map(|_| {
                            let service = service.clone();
                            tokio::spawn(async move {
                                let mut samples = Vec::with_capacity(iterations);
                                for _ in 0..iterations {
                                    let start = Instant::now();
                                    let future = if strategy == "shared" {
                                        let mut service = service.lock().await;
                                        let locked = Instant::now();
                                        poll_fn(|cx| service.poll_ready(cx)).await.unwrap();
                                        let ready = Instant::now();
                                        let future = service.call(());
                                        (future, locked, ready, Instant::now())
                                    } else {
                                        // This models independently cloneable services only.
                                        let mut service = Probe { mode, yielded: false, timer: None };
                                        let locked = Instant::now();
                                        poll_fn(|cx| service.poll_ready(cx)).await.unwrap();
                                        let ready = Instant::now();
                                        let future = service.call(());
                                        (future, locked, ready, Instant::now())
                                    };
                                    future.0.await.unwrap();
                                    samples.push((
                                        future.1.duration_since(start).as_nanos() as u64,
                                        future.2.duration_since(future.1).as_nanos() as u64,
                                        future.3.duration_since(future.2).as_nanos() as u64,
                                        start.elapsed().as_nanos() as u64,
                                    ));
                                }
                                samples
                            })
                        })
                        .collect();
                    let mut samples = Vec::with_capacity(workers * iterations);
                    for task in tasks {
                        samples.extend(task.await.unwrap());
                    }
                    let elapsed = start.elapsed().as_secs_f64();
                    let count = samples.len() as f64;
                    let mean = |index: usize| {
                        samples
                            .iter()
                            .map(|s| [s.0, s.1, s.2][index] as f64)
                            .sum::<f64>()
                            / count
                    };
                    let mut locks: Vec<_> = samples.iter().map(|s| s.0).collect();
                    let mut readiness: Vec<_> = samples.iter().map(|s| s.1).collect();
                    let mut total: Vec<_> = samples.iter().map(|s| s.3).collect();
                    println!(
                        "{strategy},{mode},{workers},{:.0},{:.0},{},{:.0},{},{:.0},{}",
                        count / elapsed,
                        mean(0),
                        percentile(&mut locks),
                        mean(1),
                        percentile(&mut readiness),
                        mean(2),
                        percentile(&mut total)
                    );
                }
            }
            }
        });
}
