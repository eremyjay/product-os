use product_os_pathway::{
    map_response, service_fn as pathway_fn, RequestContext, Service as PathwayService,
    ServiceBuilder as PathwayBuilder,
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    convert::Infallible,
    future::{ready, Future, Ready},
    hint::black_box,
    mem::size_of_val,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    task::{Context, Poll, Waker},
    time::Instant,
};
use tower::{service_fn as tower_fn, Service as TowerService, ServiceBuilder as TowerBuilder};

struct Allocator;
static TRACK: AtomicBool = AtomicBool::new(false);
static ALLOCS: AtomicUsize = AtomicUsize::new(0);
static BYTES: AtomicUsize = AtomicUsize::new(0);
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() && TRACK.load(Ordering::Relaxed) {
            ALLOCS.fetch_add(1, Ordering::Relaxed);
            BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}
#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

fn handler(value: u64) -> Ready<Result<u64, Infallible>> {
    ready(Ok(value.wrapping_add(1)))
}
fn increment(value: u64) -> u64 {
    value.wrapping_add(1)
}

fn pathway_five() -> impl PathwayService<u64, Response = u64, Error = Infallible> {
    PathwayBuilder::new()
        .wrap(map_response(increment))
        .wrap(map_response(increment))
        .wrap(map_response(increment))
        .wrap(map_response(increment))
        .wrap(map_response(increment))
        .build(pathway_fn(handler))
}
fn pathway_ten() -> impl PathwayService<u64, Response = u64, Error = Infallible> {
    PathwayBuilder::new()
        .wrap(map_response(increment))
        .wrap(map_response(increment))
        .wrap(map_response(increment))
        .wrap(map_response(increment))
        .wrap(map_response(increment))
        .wrap(map_response(increment))
        .wrap(map_response(increment))
        .wrap(map_response(increment))
        .wrap(map_response(increment))
        .wrap(map_response(increment))
        .build(pathway_fn(handler))
}
fn tower_five() -> impl TowerService<u64, Response = u64, Error = Infallible> {
    TowerBuilder::new()
        .map_response(increment)
        .map_response(increment)
        .map_response(increment)
        .map_response(increment)
        .map_response(increment)
        .service(tower_fn(handler))
}
fn tower_ten() -> impl TowerService<u64, Response = u64, Error = Infallible> {
    TowerBuilder::new()
        .map_response(increment)
        .map_response(increment)
        .map_response(increment)
        .map_response(increment)
        .map_response(increment)
        .map_response(increment)
        .map_response(increment)
        .map_response(increment)
        .map_response(increment)
        .map_response(increment)
        .service(tower_fn(handler))
}

fn run<F: Future<Output = Result<u64, Infallible>>>(future: F) -> u64 {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(Ok(value)) => value,
        Poll::Ready(Err(never)) => match never {},
        Poll::Pending => panic!("unexpected pending"),
    }
}
fn tower_call<S: TowerService<u64, Response = u64, Error = Infallible>>(
    service: &mut S,
    request: u64,
) -> u64 {
    assert!(matches!(
        service.poll_ready(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(()))
    ));
    run(black_box(service.call(request)))
}

fn measure(name: &str, future_size: usize, mut invoke: impl FnMut(u64) -> u64, count: u64) -> u64 {
    for i in 0..10_000 {
        black_box(invoke(black_box(i)));
    }
    let count_alloc = 100_000u64;
    let before = ALLOCS.load(Ordering::Relaxed);
    let bytes_before = BYTES.load(Ordering::Relaxed);
    TRACK.store(true, Ordering::Relaxed);
    for i in 0..count_alloc {
        black_box(invoke(black_box(i)));
    }
    TRACK.store(false, Ordering::Relaxed);
    let allocations = ALLOCS.load(Ordering::Relaxed) - before;
    let bytes = BYTES.load(Ordering::Relaxed) - bytes_before;
    let start = Instant::now();
    let mut checksum = 0u64;
    for i in 0..count {
        checksum = checksum.wrapping_add(black_box(invoke(black_box(i))));
    }
    println!(
        "{name},{count},{:.2},{count_alloc},{allocations},{bytes},{future_size},{checksum}",
        start.elapsed().as_nanos() as f64 / count as f64
    );
    checksum
}

fn compare<P, T>(name: &str, pathway: &P, tower: &mut T, context: &RequestContext, count: u64)
where
    P: PathwayService<u64, Response = u64, Error = Infallible>,
    T: TowerService<u64, Response = u64, Error = Infallible>,
{
    let pathway_size = size_of_val(&pathway.execute(0, context));
    assert!(matches!(
        tower.poll_ready(&mut Context::from_waker(Waker::noop())),
        Poll::Ready(Ok(()))
    ));
    let tower_size = size_of_val(&tower.call(0));
    let tower_first = std::env::var("PATHWAY_BENCH_ORDER").as_deref() == Ok("tower-first");
    let (p, t) = if tower_first {
        let t = measure(
            &format!("tower_{name}"),
            tower_size,
            |i| tower_call(tower, i),
            count,
        );
        let p = measure(
            &format!("pathway_{name}"),
            pathway_size,
            |i| run(black_box(pathway.execute(i, context))),
            count,
        );
        (p, t)
    } else {
        let p = measure(
            &format!("pathway_{name}"),
            pathway_size,
            |i| run(black_box(pathway.execute(i, context))),
            count,
        );
        let t = measure(
            &format!("tower_{name}"),
            tower_size,
            |i| tower_call(tower, i),
            count,
        );
        (p, t)
    };
    assert_eq!(p, t);
    let wrappers: u64 = name.parse().expect("wrapper count");
    let expected = ((count as u128 * (count - 1) as u128 / 2)
        + (count as u128 * (wrappers + 1) as u128)) as u64;
    assert_eq!(p, expected, "service stack produced an unexpected result");
}

fn main() {
    let count: u64 = std::env::var("PATHWAY_BENCH_ITERATIONS")
        .ok()
        .map(|x| x.parse().expect("invalid PATHWAY_BENCH_ITERATIONS"))
        .unwrap_or(1_000_000);
    assert!(count > 0);
    let context = RequestContext::new();
    println!("strategy,iterations,ns_per_call,allocation_iterations,allocations,allocated_bytes,future_bytes,checksum");
    compare(
        "0",
        &pathway_fn(handler),
        &mut tower_fn(handler),
        &context,
        count,
    );
    compare(
        "1",
        &PathwayBuilder::new()
            .wrap(map_response(increment))
            .build(pathway_fn(handler)),
        &mut TowerBuilder::new()
            .map_response(increment)
            .service(tower_fn(handler)),
        &context,
        count,
    );
    compare("5", &pathway_five(), &mut tower_five(), &context, count);
    compare("10", &pathway_ten(), &mut tower_ten(), &context, count);
}
