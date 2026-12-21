# Product OS Web Analytics

[![Crates.io](https://img.shields.io/crates/v/product-os-web-analytics)](https://crates.io/crates/product-os-web-analytics)
[![Documentation](https://docs.rs/product-os-web-analytics/badge.svg)](https://docs.rs/product-os-web-analytics)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-web-analytics)

Product OS Web Analytics defines a validated event envelope, a bounded first-party event catalog, and optional delivery integrations for Google Analytics 4 and the Product OS Store outbox.

## Feature flags

| Feature | Default | Description |
|---------|---------|-------------|
| `ga4` | No | Enables the Google Analytics 4 adapter and its Product OS Request and Log Trace integrations. |
| `store-outbox` | No | Enables durable capture and delivery through Product OS Store's analytics outbox. |

The default feature set is empty. Enable only the integrations used by the application.

## Installation

```toml
[dependencies]
product-os-web-analytics = { version = "0.0.12", default-features = false, features = ["ga4", "store-outbox"] }
```

## Documentation

Full API documentation is available at [docs.rs/product-os-web-analytics](https://docs.rs/product-os-web-analytics).

## Usage

Use `AnalyticsEvent::new` for trusted server or system events. Use `AnalyticsEvent::from_browser` at the collector boundary to enforce browser consent and validate the allowlisted payload before delivery.

For authenticated activity with consent, call `set_authenticated_user` with the opaque
account UUID from the application's verified session. Never take this ID from a browser
payload or use an email or other personal information. The GA4 adapter sends it as the
top-level `user_id`. Anonymous events omit it.

Browser and session identifiers remain separate from account identity. When no browser ID
is available, authenticated events use a stable fallback client ID. Existing stored events
without a user ID remain readable.

## Overview

The event envelope carries a stable event name, schema version, timestamps, trusted source, bounded application context, and validated properties. Raw URLs, credentials, and arbitrary event names are not part of the browser event contract.

## Features

- Validate event names, sources, environments, screens and properties.
- Enforce consent for browser events.
- Enable GA4 delivery or the Product OS Store analytics outbox as needed.

## Quick start

```rust
use chrono::Utc;
use product_os_web_analytics::{AnalyticsEvent, Environment, EventName, EventSource};
use std::collections::BTreeMap;

fn signup_event() -> Result<AnalyticsEvent, product_os_web_analytics::EventValidationError> {
    let now = Utc::now();
    AnalyticsEvent::new(
        EventName::SignUp,
        EventSource::Api,
        Environment::Production,
        now,
        now,
        None,
        BTreeMap::new(),
    )
}
```

The event catalog covers the Product OS web application. Review the schema and
consent requirements before forwarding events to an external provider.

## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Destination diagnostics

The GA4 hook reports validation, configuration and delivery outcomes. HTTP
events include the status and distinguish authorization, rate-limit and server
errors. A successful HTTP response does not confirm downstream processing.

A provider report with issues emits a Warn rejection and an issue count.
The caller still receives the report. Its descriptions may contain submitted
input, so keep them out of ordinary logs.

Use `Ga4Destination::with_endpoint_and_log_trace` to observe construction
failures. The hook distinguishes missing credentials and invalid endpoints
without recording their values. `with_log_trace` also attaches the hook to
the existing HTTP client. Custom policies should cover both Analytics and
Request events.

## Outbox dispatcher diagnostics

With `store-outbox`, use `AnalyticsDispatcher::new(...).with_log_trace(trace)`.
Events include batch duration and counts for claimed, delivered, retried,
dead-lettered and lost-lease items. Invalid events are rejected before delivery.

Acknowledgement and retry events confirm an outbox update only after it returns
successfully. If delivery succeeds and acknowledgement fails, a later attempt
may deliver the event again. Payloads, event IDs and lease tokens are excluded.

## Capture diagnostics

Use `StoreAnalyticsCapture::new(...).with_log_trace(trace)` for validation,
serialization and append events. Counts describe requested destinations and
statements. An accepted append does not confirm provider delivery.

An interrupted append has an unconfirmed outcome. The event does not establish
whether the backend cancelled or rolled back the write.
