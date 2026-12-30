# product-os-pathway

Protocol-independent async service primitives. The core provides a borrowing
service interface, a function adapter, request deadlines, cooperative
cancellation and typed execution errors. It does not require Tower or an async
runtime. The core execution model is a borrowing `Service` contract; the
crate is pre-1.0 and its API may still change before a stable release.
See [MIGRATION.md](MIGRATION.md) for feature profiles, integration guidance,
Tower compatibility, and the current deprecation status.

Enable the optional `middleware` feature for the shared HTTP request/response
middleware contracts used by Product OS integrations. This adds no Tower
dependency; Router's `tower-middleware` feature supplies the separate Tower
service adapters. Router forwards this as `pathway-middleware`; Server exposes
it as `pathway-middleware`. Both crates re-export the contracts from their crate roots.

```toml
[dependencies]
product-os-pathway = { version = "0.0.1", features = ["middleware"] }
```

```rust
use product_os_pathway::{service_fn, RequestContext, Service};
use std::convert::Infallible;

# async fn example() {
let service = service_fn(|value: u32| async move { Ok::<_, Infallible>(value + 1) });
let context = RequestContext::new();
assert_eq!(service.execute(41, &context).await.unwrap(), 42);
# }
```

Contexts carry absolute monotonic deadlines; they do not enforce them on their
own. `execute_with_context` applies cancellation and deadline checks around a
service future using a `Timer`. When outcomes are ready on the same poll it
checks cancellation, then deadline, then the service result. It does not hold
a deadline over a response body consumed after the service returns.
Child contexts use the earliest deadline and share the parent's optional
cancellation scope. Cancellation is cooperative: dropping a future stops local
polling, while remote work may need an independent cancellation mechanism.

Optional `MetadataBuilder` values use caller-specified entry and UTF-8 byte
limits. Built metadata is immutable and shared by child contexts; debug output
omits keys and values. Limits cover key/value bytes and entry count, not exact
allocator overhead. Metadata is not encrypted.

Services can borrow their context and need not be `Send` or `Sync`. A spawned
task must meet the bounds of its runtime and own any data needed for its
`'static` lifetime. The function adapter accepts a request and returns an owned
future. `service_fn_with_context` passes an owned context clone to the function;
implement `Service` directly when the future must borrow the context.
Because `Service` uses a generic associated future, it is not dyn-compatible;
use `BoxService` or `SendBoxService` when a type-erased boundary is required.
In particular, a future carrying `&S` can be `Send` only if `S` is `Sync`;
spawning it also requires the task to own or otherwise provide data with the
required lifetime. `Spawn` requires both the future and its output to be
`Send + 'static`.

Run `cargo run --release --example local` for a non-Send service and
`cargo run --release --example sendable` for a service moved into a spawned task.

`ServiceBuilder` composes wrappers in registration order: the first wrapper is
outermost on requests, and response/error processing runs in reverse. Request,
response and error mappings use static futures; `from_fn` and `send_from_fn`
are explicit local and sendable boxed-future boundaries that may short-circuit.
`BoxService`/`BoxWrapper` provide
local type erasure; `SendBoxService`/`SendBoxWrapper` require sendable services
and futures. These boxed boundaries allocate a service box at construction and
a future box per call.

`DeadlineWrapper` enforces the context's absolute deadline and cancellation with
a statically composed future. `TimeoutWrapper` creates a child context with a
relative deadline and uses a local boxed future; `SendTimeoutWrapper` supplies a
sendable boxed alternative. Each preserves an earlier parent
deadline. Place either wrapper outside a queue to include queue waiting. Inside a
queue, it begins enforcing only when the inner service is invoked. Neither wrapper
extends its scope over a response body consumed after the service returns.

```rust
use product_os_pathway::{map_request, map_response, service_fn, RequestContext, Service, ServiceBuilder};
use std::convert::Infallible;

# async fn example() {
let handler = service_fn(|value: u32| async move { Ok::<_, Infallible>(value * 2) });
let service = ServiceBuilder::new()
    .wrap(map_request(|value: u32| value + 1))
    .wrap(map_response(|value: u32| value + 3))
    .build(handler);
assert_eq!(service.execute(4, &RequestContext::new()).await.unwrap(), 13);
# }
```

Enable the `tokio-runtime` feature for the `TokioRuntime` implementations of
`Timer` and `Spawn`. Construct timers and spawn tasks inside an active Tokio
runtime. Dropping a Tokio spawn handle detaches its task.

Each pending `CancellationToken::cancelled` future registers a waker until it
is dropped or the token is cancelled. Callers must bound concurrent waiters if
they require bounded cancellation state.

`ConcurrencyLimit` provides shared weighted capacity and a bounded FIFO waiter
queue. `try_acquire` rejects immediately, while `acquire` waits if a queue slot
is available. Dropping an acquisition removes its waiter; dropping a permit
returns capacity. `Permit::scope` holds the permit for the wrapped future,
including cancellation and unwinding. To cover a streamed response body, wrap
the body-consumption future rather than only the response-producing future. With
the optional `http-body` feature, `Permit::hold_body` instead wraps an
`http_body::Body`, keeping capacity until the producer signals end of stream,
returns an error, or is dropped. The body producer is dropped before capacity is returned. The wrapper
does not acquire a permit or automatically wrap a response, and local body drop
does not guarantee remote work has stopped.
`BodyConcurrencyWrapper` combines admission with this body scope for services that
return `http::Response<B>`: it transfers the permit to the response body while
preserving status, headers and extensions. A deadline wrapper around it covers
admission and response production; apply a separate body timeout where needed.
`execute_admitted` applies the same context deadline to admission and execution,
returning overload and other admission errors separately from service errors.
`ConcurrencyWrapper` adds the same waiting or rejecting capacity control to a
wrapper stack; place timeout/deadline wrappers outside it to cover queue waiting.

`PriorityConcurrencyLimit` adds a bounded shared queue with weighted
high/normal/low service turns (3:2:1), deadline ordering within each class,
and optional per-class reservations of waiter slots. After five
deadline-ordered grants in a class, its next turn promotes the oldest eligible
waiter, which bounds deadline overtaking. A request whose weight exceeds the
currently available capacity is skipped until it can fit. Queue deadlines
order waiters but do not expire them; use `execute_priority_admitted` with a
context timer to enforce the request deadline and cancellation. Dropping the
waiting execution removes its queue entry. `PriorityPermit` can scope a
service future or, with `http-body`, retain capacity through body consumption.

`AdaptiveConcurrency` is an opt-in, caller-fed controller for a shared
`ConcurrencyLimit`. Configure minimum and maximum capacity, an initial target,
a latency target, warm-up samples and the number of good observations needed
for each one-unit increase. Overload or latency above 110% of target reduces
the target by about one quarter; latency below 90% can increase it gradually.
`observe_window` summarizes a supplied window using its maximum latency and
whether any sample overloaded, then applies at most one adjustment. It does
not collect telemetry, set window boundaries or spawn a feedback task. A
capacity reduction leaves existing permits valid and blocks new work until
usage falls below the new target.

`FixedWindow` and `TokenBucket` are shared, non-blocking rate limiters. They
accept weighted costs and return either remaining whole units or a retry delay;
they do not queue or sleep. Token buckets preserve fractional refill without
floating-point arithmetic. Their `_at` methods accept nondecreasing monotonic
instants for deterministic clocks. `RateLimitWrapper` charges once when first
polled and does not refund a charge on cancellation or inner failure. Placing
it outside a concurrency wrapper can therefore charge a request that the inner
wrapper rejects; reversing the wrapper order changes that behavior.

`TenantLimit` provides reject-only weighted admission with one shared global
capacity and a per-tenant capacity. Tenant count and identifier length are
bounded, and idle tenant entries are removed when their last permit is dropped.
Tenant identifiers are omitted from debug output.

`DestinationPool` bounds active membership count and key length. Endpoint values
are caller-owned and are not size-limited by the pool. A lease or cloned
`DestinationHandle` keeps its endpoint value alive after removal, so callers
that need a process-wide memory bound must also bound outstanding leases and
handles. A discovery snapshot is validated before it changes membership, but
the caller owns the snapshot allocation until it is applied or dropped.

`CircuitBreaker` rejects calls after a configured number of consecutive
failures, then admits a bounded number of half-open probes after its cooldown.
Callers report success or failure on each permit; dropping an unfinished permit
is neutral and releases its probe slot. Results from calls admitted before a
state transition cannot affect the new state. The breaker does not classify
errors or impose a timeout, and bulkhead capacity can be composed separately
using `ConcurrencyLimit`. The `_at` methods accept monotonic times from a
single clock for deterministic operation.

`CircuitBreakerWrapper` applies a shared breaker to a service stack. Its
classifier chooses success, failure, or ignore for each completed inner result,
so callers can distinguish downstream failures from local overload. Rejections
are returned separately from inner errors. Dropping an in-flight call is
neutral and returns any probe slot after dropping the inner future. The wrapper
covers the service future, not a response body consumed later. ServiceWrapper order
determines whether the classifier sees errors from other policies.

`execute_retry` performs sequential, bounded attempts with exponential backoff
and caller-supplied jitter. A replay policy must explicitly reproduce a request;
`NeverReplay` declines all replays. Callers classify retryable service errors
and are responsible for verifying idempotency and replayable bodies. A shared
`AttemptBudget` counts initial attempts as well as retries across all its
clones. A reservation is not refunded on cancellation, so accounting remains
conservative. The same context covers attempts and backoff. Jitter is supplied
by the caller and capped by the configured maximum; use independent entropy
when randomization is required. No attempt is spawned in the background.
`RetryWrapper` and `SendRetryWrapper` expose the same policy in a service stack,
boxing one orchestration future per call. Place admission inside retry to apply
it to each attempt. Nested retry and hedge wrappers reserve independently even
when they share a budget, so one downstream call can consume multiple units.

`execute_hedged` can start one backup after a delay when an explicit replay
policy permits duplication. A primary service error starts the backup early;
the first success wins, while two service errors are returned together. Both
attempts consume the same `AttemptBudget` used by retries. If no backup budget
remains, the primary continues alone. Cancellation and deadlines end local
polling, and the losing future is dropped; remote work may need independent
cancellation. On simultaneous completion the primary is polled first.
`HedgeWrapper` and `SendHedgeWrapper` expose the same operation in a service stack,
with one boxed orchestration future per call. Their cloned attempt budget is
shared across requests and does not refill. Put a concurrency or breaker wrapper
inside the hedge wrapper when each attempt must pass that policy separately.
The `recover` wrapper can explicitly turn inner errors into responses when an
integration requires an infallible service. Its mapper also receives cancellation
and deadline errors from inner wrappers, so callers choose their response policy.

`DestinationPool` keeps a bounded membership table and selects fresh, healthy
destinations using least outstanding calls or caller-sampled power of two
choices. Health observations carry monotonically increasing sequences and
timestamps; expired, out-of-order and removed-incarnation updates cannot make a
destination selectable. Removing an endpoint prevents new selections while
existing leases retain its value until dropped. A lease tracks one outstanding
call and releases it on drop. Keep it through body consumption when that is part
of the load being measured. The pool bounds entry count and key length, not the
size of endpoint values or handles and leases retained by callers. Power-of-two
sampling uses caller-supplied randomness and modulo reduction.
`lease_at` selects an explicitly chosen current handle without fallback; it
still requires fresh healthy status. Callers must enforce any authorization,
per-destination capacity and locality rules outside the pool.

`DiscoverySource` supplies complete snapshots without selecting a runtime or
starting background tasks. `refresh_discovery` fetches one snapshot and
applies it atomically. Snapshot sequences must increase for the lifetime of a
pool; an empty snapshot removes all current members. Duplicate keys, invalid
keys, oversized snapshots and stale sequences are rejected without a partial
update. Providers must change a member's revision when its endpoint value
changes. An unchanged revision preserves the endpoint identity, outstanding
leases and newer health observations; a changed revision invalidates old
handles while existing leases remain usable. `DestinationPool::handle` returns
the current incarnation for health updates, but it may become stale immediately.
Callers own scheduling, cancellation, retry and sequence persistence across
provider reconnects. The pool bounds snapshot entry count and key length, not
the size of caller-owned values or snapshots before they are submitted.

Enable `tower-compat` for Tower interoperability. `FromTower` shares one Tower
service instance and serializes readiness and `call` on that instance, releasing
the driver before awaiting the response. Cancelling a waiting call releases the
driver; resources retained inside the Tower service remain under its control.
Native contexts are not interpreted by this adapter. `LocalFromTower` supports
non-`Send` work. Both allocate one boxed future per invocation.

`FromTowerFactory` and `LocalFromTowerFactory` instead create a separate Tower
service for each call. Cancelling readiness drops that service; after `call`,
the service is dropped and its owned response future lives until completion or
cancellation. This allows ordinary RAII-owned readiness reservations and
response resources to be released on cancellation. Resources delegated outside
those values remain the provider's responsibility. The factory must share any
state and concurrency limits needed across calls; these adapters impose no
global bound. They also allocate one boxed future per invocation.

`ToTower` and `LocalToTower` construct an owned context for each request using a
caller-supplied factory. Their Tower readiness always succeeds; native admission
and errors occur while polling the call future. The adapters share the native
service and allocate one owned, `'static` boxed future per call. Tower and native
errors pass through without conversion. `TowerLayer` applies a Tower `Layer`
through Pathway's `wrap` interface, so it boxes at each boundary and uses the factory's context
for the inner service rather than forwarding the outer native context. These
adapters do not support Tower middleware requiring borrowed request futures across the
Tower boundary; `ToTower` additionally requires sendable native futures.

## Performance smoke check

Run `python3 scripts/bench_report.py --runs 1 --iterations 10000 --output /tmp/pathway-bench`
for a release-profile smoke check. The script builds the `stack_smoke` benchmark
with `cargo build --release --bench`, checks that equivalent Tower and Pathway
stacks return matching results, and records raw samples, allocation counts and
future sizes. Add `--offline` when dependencies are already cached.
The report includes same-run Pathway-to-Tower timing ratios and allocation
differences for each wrapper depth. These short synthetic measurements are
informational and do not establish a general performance advantage.

For repeated measurements, use at least three runs and supply a prior
`results.json` with `--baseline`. The report compares timings only when the
compiler, CPU, platform, build flags, benchmark source, manifest, lockfile and
iteration count match.
It flags changes exceeding both a 20% screening floor and a margin derived from
the median absolute deviations. Flags are informational and do not establish a
release threshold. The benchmark covers immediately-ready response maps; it
does not represent pending work, admission or network workloads.

Licensed under Apache-2.0.
