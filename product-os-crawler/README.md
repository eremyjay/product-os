# Product OS : Crawler

[![Crates.io](https://img.shields.io/crates/v/product-os-crawler)](https://crates.io/crates/product-os-crawler)
[![Documentation](https://docs.rs/product-os-crawler/badge.svg)](https://docs.rs/product-os-crawler)
[![Rust 1.82+](https://img.shields.io/badge/rust-1.82%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-crawler)

Browser-based web crawling with link following, throttling, and content scoring.

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `scoring` | yes | Content scoring for crawl prioritization |
| `following` | yes | Link following and extraction |
| `throttling` | yes | Request throttling and rate limiting |
| `actor-support` | yes | Actor-based content processing (via Product OS Browser) |

**`default` features:** `scoring`, `following`, `throttling`, `actor-support`


## Installation

```toml
[dependencies]
product-os-crawler = "0.0.22"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-crawler](https://docs.rs/product-os-crawler).




## Installation

Use the Rust crate package manager [cargo](https://www.rust-lang.org/tools/install) to install Product OS : Crawler.

```bash
cargo add product-os-crawler
```

or add Product OS : Crawler to your cargo.toml ```[dependencies]``` section.

```toml
[dependencies]
product-os-crawler = { version = "0.0.22", features = [], default-features = true }
```

## Features

The crawler supports the following operations.

- **Browser-based crawling**: Uses headless browsers for JavaScript-rendered content
- **Multiple Crawl Strategies**: Focus, Deep, and Broad-Deep crawling modes
- **Throttling**: Limits request rates and backs off when needed
- **Link Following**: Automatic discovery and queueing of related pages
- **Content Scoring**: Extensible scoring system for content prioritization
- **Actor System**: Pluggable actor-based content processing pipeline

## Usage

### Basic Example

```rust
use product_os_crawler::{Crawler, CrawlMethod};

#[tokio::main]
async fn main() {
    // Create configuration instances
    let crawler_config = product_os_configuration::Crawler::default();
    let browser_config = product_os_browser::Browser::default();
    let proxy = product_os_proxy::Proxy::default();
    let kv_store_config = product_os_configuration::KeyValueStore::default();
    let queue_store_config = product_os_configuration::QueueStore::default();

    // Create the crawler
    let mut crawler = Crawler::new(
        crawler_config,
        browser_config,
        proxy,
        kv_store_config,
        queue_store_config,
        vec![], // actor scripts
        vec![], // browser helpers
    );

    // Initialize the crawler (connects stores, starts proxy, initializes browsers)
    crawler.init_service_mut().await.expect("Failed to initialize crawler");

    // Seed a URL to start crawling
    crawler.seed_url(
        "https://example.com".to_string(),
        CrawlMethod::FocusCrawl
    );

    // The crawler will now process URLs in the background
}
```

### Crawl Methods

The crawler supports different strategies for following links:

#### Focus Crawl
Stays strictly within the seed domain.

```rust
crawler.seed_url(
    "https://example.com".to_string(),
    CrawlMethod::FocusCrawl
);
```

#### Deep Crawl
Follows links deeply within the same domain with configurable depth limits.

```rust
crawler.seed_url(
    "https://example.com".to_string(),
    CrawlMethod::DeepCrawl
);
```

#### Broad-Deep Crawl
Can traverse to related domains based on breadth settings.

```rust
crawler.seed_url(
    "https://example.com".to_string(),
    CrawlMethod::BroadDeepCrawl
);
```

#### Ignore
Processes single URLs without following any links.

```rust
crawler.seed_url(
    "https://example.com/specific-page".to_string(),
    CrawlMethod::Ignore
);
```

## Architecture

The crawler consists of several key components:

- **Crawler**: Main service coordinating all operations
- **Seeder**: Manages browser instances and request queuing
- **CrawlerActor**: Implements content processing pipeline
- **Follower**: Discovers and enqueues links from pages
- **Scorer**: Assigns priority scores to content

## Configuration

The crawler behavior can be configured through:

- Crawl depth and breadth limits
- Revisit delays
- Throttling parameters (frequency, rate, wait times)
- Feature toggles (scrolling, clicks, scoring, following, acting)
- Browser and proxy settings

See the `product-os-browser` crate for browser configuration options.

### Agent-browser stack (LLM automation)

**`product-os-crawler`** embeds `product-os-browser` directly for scheduled/batch crawling (Focus/Deep/Broad-Deep strategies, throttling, scoring).

For **interactive LLM agents** (observe/act loop, MCP, collect forms, session capture), use **`product-os-agents-browser`** on top of the same browser + proxy stack. It exposes HTTP/MCP APIs and vault-backed secret handling rather than crawl queues.

See the `product-os-agents-browser` documentation for its architecture.

## Examples

See the `examples/` directory for more detailed usage examples:

- `basic_crawler.rs`: Simple crawler setup

Run examples with:

```bash
cargo run --release --example basic_crawler
```

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

### Diagnostic outcomes

Crawler event schemas require an operation, stage, reason, reviewed explanation,
and observed outcome. The shared tracing adapter's crawler policy maps lifecycle
and download completion to Info, URL/lifecycle rejection and continued degradation to Warn,
and operation failure to Error. Seed receipt, revisit skips, and candidate-link
counts are Debug. Ordinary events exclude URLs, domains, request bodies, page
content, and raw browser/storage messages.

Seed receipt is distinct from acceptance: the accepted event now occurs only
when the enqueue call returns success. This does not establish persistence for a
no-op backend or completion of a download. Revisit policy skips have a separate
event. Invalid stored visit timestamps return a diagnosed enqueue failure instead
of panicking or being mislabelled as a revisit-delay skip.

Store connection and link/seed enqueue failures preserve typed storage causes.
Browser status/lock failures no longer silently appear as a busy worker, and
browser download errors retain their typed category. Download completion includes
a duration and does not claim that link ingestion, artifact persistence, or the
whole crawl completed. Candidate-link counts explicitly precede filtering and
queueing.

Removed queue records are decoded without an unwrap: malformed records produce a
failure event, typed empty queues remain quiet, and storage-read failures report
continued degradation before the existing queued-domain fallback. Invalid records
have already been removed; this change does not add a dead-letter queue or retry.

Remaining coverage includes ignored state-store writes and reads, corrupt domain
state, admission/deferred/duplicate-domain outcomes, backend identity and no-op
semantics, retry/cancellation, task supervision, robots/depth/size enforcement,
proxy setup detail, crawl-wide partial/completion summaries, source/stack reports,
and host filter/delivery verification. Native browser/network fault injection is
still required; diagnostic capture tests do not prove complete crawl behavior.

### State-store diagnostics

Seeder state reads/writes and follower revisit-history reads now use the injected
hook. `product_os.crawler.state.returned` is Debug (read returned, one write
accepted, or a typed missing key/group); `state.degraded` is Warn when a caller
continues after another storage error. Required fields describe read/write,
reviewed state category, reason, explanation, outcome and elapsed milliseconds.
Errors include a typed cause and reviewed cause explanation. Keys, domains,
values and driver error text are excluded.

A returned write is not a multi-key transaction, durable persistence or crawl
completion. Existing behavior that defaults after failed reads or ignores failed
writes is preserved and now visible; associated state can be inconsistent. These
events do not validate decoded state, prevent concurrent lost updates, repair
throttling calculations, or handle every panic. Successful state calls are kept
at Debug because throttling can perform many calls per request.

`seed.accepted` now describes a successful queue call (`reason=queue_returned`,
`outcome=accepted`), replacing the earlier `queue_inserted`/`queued` values.
A sink queue can acknowledge without retaining a request. Consumers matching
these field values should migrate accordingly. The real in-memory queue test
currently documents a separate existing initialization defect: the first enqueue
fails because `queue_lengths` is absent. That failure remains an operation error,
and does not emit seed acceptance.

### Actor steps and corrupt visit history

The crawler now observes awaited refresh-before-scroll, scroll, custom actor,
refresh-before-click and click calls. Step events require stage, reason,
explanation, outcome and elapsed time. Custom actors include a zero-based index;
returned errors include their typed browser category and reviewed cause hints.
Returned calls are Debug, ignored errors Warn, dropped pending calls Info and
unwinding panics Error. A custom actor returning an action is explicitly described
as ignored, matching existing behavior. A successful call does not prove that
nested browser helpers succeeded or that a whole page/crawl completed.

Follower visit history now warns on JSON EOF/syntax/shape errors and unsupported
timestamp ranges. The explanation states that the existing fallback permits an
enqueue attempt without the revisit delay; corrupt history is not rewritten.

Dropping a polled step does not prove that browser effects were undone or that
separately spawned scoring/following tasks stopped. Unpolled futures emit nothing,
and aborting processes cannot emit Drop diagnostics. Tests cover controlled step
futures and real stored-history reads, not a live browser session. Detached task
supervision, nested browser-helper errors, remaining state decode panics, source
locations/stacks and deployed host delivery still need coverage.

### Detached task lifecycle

All five crawler task spawn sites now report task submission, first poll, body
return, interruption or unwinding panic. The generated `task_id` connects these
records; tasks spawned inside another observed crawler task also carry its
`parent_task_id`. Neither ID encodes a domain, request or user value. Lifecycle
records include task kind, phase, reason, explanation and total elapsed time;
`run_duration_ms` appears only after the first poll.

Normal lifecycle records are Debug, unconfirmed interruption is Info, and panic
or missing runtime is Error. A missing Tokio runtime is logged before the existing
unsupported call panics. A captured guard also observes runtime shutdown before
a task's first poll. Submission can be emitted after start/return on another
thread; it only means the spawn call returned a handle.

Returning the default scoring task is explicitly a no-op. Follow/status returns
are dispatch returns, and download/link-search returns can follow internally
handled errors. None imply successful child work or whole-crawl completion.
The wrapper preserves detachment: it adds no joins, draining, cancellation tree,
retries or recovery. Parent IDs correlate lifecycle records, not every underlying
browser/store event. Drops cannot prove rollback or child-task termination;
process abort and the runtime's existing panic hook remain outside these events.

### Initialization results

Crawler initialization reports its current phase and counts of discovered browser
instances, initialization calls, returned calls, errors and lock timeouts. The
`discovery_complete` flag distinguishes an observed zero count from failure before
discovery. Browser initialization errors and skipped browser locks warn while the
existing API continues. Final proxy success with zero browsers or partial browser
initialization is also a warning; successful calls are not a readiness assertion.

The ten-second seeder/browser lock limits and shared thirty-second proxy lock/start
budget are unchanged. Proxy-lock timeout and proxy-start timeout have distinct
reasons and stages. Browser initialization itself still has no added deadline.
Pending cancellation and unwinding panics report partial observed counts without
claiming rollback. Proxy service errors currently contain no underlying typed
error; the event says so rather than inventing one.

The new `startup.*` events replace generic startup failure records. Policies must
accept the startup manifest and its count, discovery, duration and optional cause
fields. Tests exercise the real initialization path with auto-start disabled and
held locks, so no browser process, proxy listener or certificate startup runs.
Successful proxy startup and native browser launch remain unverified here.

### Dependency hook delivery

`Crawler::new_with_log_trace` now installs its hook on the key-value and queue
stores before connecting, and supplies it when Seeder constructs browser
instances. Dependency events therefore reach the host during construction and
later operations. The supplied proxy retains any preconfigured consumer and also
receives the crawler hook through `Proxy::add_log_trace`; legacy `Crawler::new`
does not erase a preconfigured proxy hook.

The shared tracing adapter/server fallback now includes Browser and Proxy
policies through `product_os_browser_proxy_default_policy`. Custom consumers
should validate the Crawler, Store, Browser and Proxy manifests, not just crawler
codes. Agents Browser uses the same Browser/Proxy mapping. Producer calls can
report both a lower-level failure and a crawler-level consequence; they are
different observations. Proxy hook additions are not deduplicated, so supplying
the same consumer through both routes can deliver the same event twice.

Tests verify actual store connection/read/queue events, browser construction and
proxy startup rejection without CA configuration, including a failing preexisting
consumer and legacy-constructor compatibility. They do not establish native
browser launch, successful proxy traffic, production subscribers or external
published-version compatibility. Store construction failures before a store
object exists still require separate coverage.
