# Product OS : Web Analytics

[![Crates.io](https://img.shields.io/crates/v/product-os-web-analytics)](https://crates.io/crates/product-os-web-analytics)
[![Documentation](https://docs.rs/product-os-web-analytics/badge.svg)](https://docs.rs/product-os-web-analytics)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-web-analytics)

Product OS : Web Analytics defines a validated event envelope, a bounded first-party event catalog, and optional delivery integrations for Google Analytics 4 and the Product OS Store outbox. It is the renamed successor to the yanked `product-os-analytics` `0.0.1` package.

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `ga4` | No | Enables the Google Analytics 4 adapter and its Product OS Request and Log Trace integrations. |
| `store-outbox` | No | Enables durable capture and delivery through Product OS Store's analytics outbox. |

The default feature set is empty. Enable only the integrations used by the application.

## Installation

```toml
[dependencies]
product-os-web-analytics = { version = "0.0.11", default-features = false, features = ["ga4", "store-outbox"] }
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-web-analytics](https://docs.rs/product-os-web-analytics).

## Usage

Use `AnalyticsEvent::new` for trusted server or system events. Use `AnalyticsEvent::from_browser` at the collector boundary to enforce browser consent and validate the allowlisted payload before delivery.

For consented, authenticated activity, call `set_authenticated_user` with the
opaque account UUID from the application's verified session. Never take this ID
from a browser payload or use an email or other personal information. The GA4
adapter sends it as the top-level `user_id`. Anonymous events omit it.
Browser and session identifiers remain separate from account identity. When no
browser ID is available, authenticated events use a stable fallback client ID.
Existing stored events without a user ID remain readable.

## Overview

The event envelope carries a stable event name, schema version, timestamps, trusted source, bounded application context, and validated properties. Raw URLs, credentials, and arbitrary event names are not part of the browser event contract.

## Features

- Validated event names, sources, environments, screens, and properties
- Consent enforcement for browser events
- Optional GA4 mapping and delivery
- Optional durable delivery through the Product OS Store analytics outbox

## Quick Start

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

The initial event catalog targets the Product OS web application integration. Review the event schema and consent requirements before forwarding events to an external analytics provider.

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).


### Destination diagnostics

The default Google collection endpoint uses the public-CA TLS profile and
bundled WebPKI roots. Custom endpoints retain the quantum authentication profile.

The GA4 destination's injected Log Trace hook now emits reviewed reason,
explanation, stage, outcome, and duration fields. Local validation retains the
specific contract violation; request errors distinguish URI, timeout, TLS, body,
and general transport failures. HTTP outcomes include the actual status and
separate authorization, endpoint, rate-limit, request, and server-error causes.
An HTTP success confirms the response status, not downstream analytics processing.

Provider validation reports with issues emit a Warn rejection with an issue count;
a parsed report is no longer automatically logged as clean validation. The API
still returns the structured report to its caller. Its field paths and descriptions
are provider data and may reflect submitted input; they are not sanitized and are
excluded from ordinary logs. Body-read failure and JSON-decode failure have distinct
stages. Existing destination error codes and retryability behavior are preserved.

Use `Ga4Destination::with_endpoint_and_log_trace(measurement_id, api_secret,
endpoint, trace)` to observe construction failures as well as delivery. It reports
missing measurement ID, missing API secret, non-HTTPS endpoint, and invalid endpoint
path as distinct configuration rejections, excluding the supplied values. Existing
constructors retain their no-op default. All constructors still apply the existing
endpoint checks; these diagnostics do not claim comprehensive URL validation.

`with_log_trace` now propagates the hook into the existing HTTP client without
rebuilding its pool. The constructor also installs the hook before client build.
Custom consumers must map both analytics and Product OS Request manifests; the
shared server policy resolver covers both. Hooks installed after construction
cannot recover earlier configuration events. Existing client clones and returned
response streams retain their previous hook selection.

The shared tracing adapter maps all destination events. The Wedding Planning
Platform registry has matching field allowlists and the new rejection code, but
its pinned dependency/serializer migration and actual host output remain pending.
Other remaining work includes collector consent/suppression outcomes, source/stack
diagnostics, and live transport/provider fault tests. No external analytics event was sent
for the diagnostic tests.


### Outbox dispatcher diagnostics

With `store-outbox`, inject the host hook using
`AnalyticsDispatcher::new(...).with_log_trace(trace)`. The default remains a no-op
hook for compatibility. The shared tracing adapter covers `outbox_events::ALL`.

Each dispatch event contains operation, reason, reviewed explanation, outcome,
elapsed batch time, and partial claimed/delivered/retried/dead-letter/lease-loss
counts. Attempt count, scheduled retry delay, and allowlisted destination reason
are included when applicable. Invalid stored events are rejected before delivery. Decode failures distinguish
JSON syntax, truncation, and envelope-shape incompatibility; decoded events retain
the specific validation category. Invalid inputs do not contribute to destination
latency because no destination call occurred.
A destination failure is recorded before attempting retry/dead-letter persistence,
so a subsequent storage failure cannot erase the original delivery outcome.

Acknowledgement, retry, and dead-letter success are logged only after the outbox
confirms the update. Missing/stale leases are explicit and do not claim a state
transition. Acknowledgement failure after successful delivery explains possible
duplicate delivery on a later attempt. Empty batches are Debug; nonempty batch
summaries are Info; failed attempts, retry schedules, and lease loss are Warn;
storage failure and dead-letter decisions are Error. Arbitrary destination names,
error codes, payloads, event IDs, and lease tokens are excluded.

Release tests use an in-memory outbox and injected storage failures, covering
claim/acknowledge/retry/dead-letter errors, missing/stale leases, invalid payloads,
retry exhaustion, idle batches, partial counts, privacy, and policy coverage.
Real database contention, dispatcher cancellation, and deployment-host
hook/pinned-version migration remain outstanding.


### Capture diagnostics

`StoreAnalyticsCapture::new(...).with_log_trace(trace)` supplies diagnostics for
local validation, retention calculation, serialization, and outbox append. Both
capture entry points use this hook; the constructor retains a no-op default.
`capture_events::ALL` is covered by the shared tracing adapter. Validation retains
the specific `EventValidationError::diagnostic_reason()`, also used by GA4.

Capture events carry operation, stage, reason, reviewed explanation, outcome,
elapsed time, requested destination count, and application statement count.
Counts describe inputs, not newly inserted rows: repeated event IDs/destinations
may already exist. Successful capture means append acceptance, not provider
delivery. Captures with no destinations receive an explicit reason. Retention
date overflow now returns `InvalidEvent` with an explanation instead of panicking.
Storage failure retains the typed store category without SQL or raw error text.

A polled capture future dropped before an append result emits an Info interruption
with an unconfirmed persistence/rollback outcome. This does not claim the backend
cancelled or rolled back. Successful appends are Debug, validation rejection Warn,
and serialization/storage failure Error. No event IDs, destination names, payloads,
or application statements are exported. Collector-side consent rejection before
an `AnalyticsEvent` exists still requires host instrumentation; real relational
transaction cancellation and deployment-host hook propagation remain unverified.
