# Product OS Crawler

[![Crates.io](https://img.shields.io/crates/v/product-os-crawler)](https://crates.io/crates/product-os-crawler)
[![Documentation](https://docs.rs/product-os-crawler/badge.svg)](https://docs.rs/product-os-crawler)
[![Rust 1.94+](https://img.shields.io/badge/rust-1.94%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-crawler)

Browser-based web crawling with link following, throttling, and content scoring.

## Feature flags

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
product-os-crawler = "0.0.29"
```

## Documentation

Full API documentation is available at [docs.rs/product-os-crawler](https://docs.rs/product-os-crawler).

## Installation examples

Add Product OS Crawler to the `[dependencies]` section of your `Cargo.toml`.

```toml
[dependencies]
product-os-crawler = { version = "0.0.29", features = [], default-features = true }
```

## Features

- Crawl JavaScript-rendered pages with a browser.
- Choose Focus, Deep or Broad-Deep link-following strategies.
- Limit request rates and back off when needed.
- Score content and use actors to process pages.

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

The crawler supports the following link strategies.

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

### Interactive browser agents

Crawler uses `product-os-browser` for scheduled and batch crawls.
For interactive agents, see `product-os-agents-browser`, which provides HTTP
and MCP APIs and vault-backed secret handling.

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

### Diagnostic outcomes

Crawler events include the operation, stage, reason, outcome and explanation.
The shared tracing policy maps completion to Info, rejection and degradation
to Warn, and failures to Error. Seed receipt and candidate counts use Debug.
Events exclude URLs, domains, request bodies, page content and raw error text.

A seed is accepted when the queue call returns successfully. A sink queue may
accept it without retaining it. Download completion does not confirm that
links or artifacts were stored. Invalid queue records are reported after
removal and are not retried.

### State and actor operations

State reads and writes use the injected hook. A write does not establish
transactional or durable storage. Failed reads may use defaults, and failed
writes may leave state inconsistent. State keys and values are excluded.

Actor step events identify the stage and, for custom actors, the index.
Ignored errors use Warn. Dropped pending calls use Info, and unwinding panics
use Error. A returned step does not confirm that the crawl completed.

### Tasks and startup

Task events include a generated task ID and, when available, a parent task ID.
They distinguish submission, first poll, return, interruption and panic.
Tasks remain detached. An interruption does not confirm that child work stopped.

Startup events report the current phase, browser counts and lock timeouts.
`discovery_complete` distinguishes zero browsers from failure before discovery.
A successful proxy start does not establish browser readiness.

### Hooks

`Crawler::new_with_log_trace` installs the hook on the stores and browser
instances. It adds the hook to the supplied proxy without replacing existing
consumers. If both hooks point to the same consumer, it may receive duplicates.
Custom policies should cover the Crawler, Store, Browser and Proxy manifests.
