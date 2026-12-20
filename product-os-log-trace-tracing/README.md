# Product OS Log Trace Tracing

[![Crates.io](https://img.shields.io/crates/v/product-os-log-trace-tracing)](https://crates.io/crates/product-os-log-trace-tracing)
[![Documentation](https://docs.rs/product-os-log-trace-tracing/badge.svg)](https://docs.rs/product-os-log-trace-tracing)
[![Rust 1.81+](https://img.shields.io/badge/rust-1.81%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-log-trace-tracing)

An optional adapter that forwards Product OS structured events to a consumer-installed [`tracing`](https://docs.rs/tracing) subscriber. Producers remain independent of `tracing`; the application controls event levels, messages, and the fields that may be forwarded.

## Migration

This transitional crate re-exports `product_os_log_trace::tracing` from
Log Trace 0.0.5. New consumers can depend directly on the core with
`features = ["tracing"]` and update their import paths. Both paths share
the same types. Older 0.0.x pins require an explicit version update.
Enable `opentelemetry` on the core when the host also needs spans.

## Feature flags

This crate has no optional Cargo features. Add `tracing-subscriber` to the host application if it needs to install a subscriber or select an output layer.

## Installation

```toml
[dependencies]
product-os-log-trace = "0.0.7"
product-os-log-trace-tracing = "0.0.6"
```

## Quick start

The adapter does not install a global subscriber. The host application owns subscriber setup and injects the returned `LogTrace` into Product OS producers.

```rust,no_run
use product_os_log_trace_tracing::product_os_server_default_hook;

fn main() {
    let _log_trace = product_os_server_default_hook("api");
    // Install the application's tracing subscriber separately, then pass
    // `_log_trace` to Product OS components that accept a LogTrace hook.
}
```

`product_os_server_default_hook` provides a baseline policy for Product OS Server lifecycle event codes. For application-specific events, construct a `TracingEventHook` with an explicit policy resolver and field allowlist. Unknown codes are emitted as safe errors without event fields. The hook also returns an error for an unmapped code, so an observed Log Trace handle counts it as a hook failure.

For a server host that needs dispatch health reporting, use
`product_os_server_observed_hook` and keep its monitor alive for the server's
lifetime. The monitor reports new counter failures directly to tracing every
minute and when dropped. Custom policies can attach counters with
`LogTrace::with_statistics` and start a `DispatchMonitor` with the desired
interval. A successful dispatch counter does not confirm sink persistence.

## Configuration and security

- The consumer selects event severity and rendered messages; producer crates do not choose them.
- Only fields listed by the policy resolver are forwarded to `tracing`.
- The adapter does not install a global subscriber, configure filtering, or choose an output sink.
- Do not include secrets or personal data in allowlisted event fields.

## Diagnostic output and coverage

Allowlisted explanation fields are encoded in the attributes JSON as
`{"text":"reviewed detail","truncated":false}`. The adapter preserves the
producer's truncation flag. Fields omitted from a policy are not exported.

Allowlisted code-location fields are encoded as
`{"component":"producer","path":"src/worker.rs","line":23,"column":9}`.
They are schema-validated source pointers, not request or error filesystem paths.

Use `validate_policy_coverage(descriptor, policy, suppressions)` in host tests
for every descriptor in each injected producer's `ALL` manifest. It rejects
unmapped codes, unknown or duplicate fields, and omitted fields. Intentional
omissions require a `FieldSuppression` with a nonempty rationale. This checks
policy completeness; it does not prove that a production host injects the hook
or enables the required logging filters.

## Documentation

See the [API documentation](https://docs.rs/product-os-log-trace-tracing) and the base [`product-os-log-trace` crate](https://docs.rs/product-os-log-trace) for event descriptors and hook types.

## Testing

```bash
cargo test --release --manifest-path product-os-log-trace-tracing/Cargo.toml
cargo check --release --manifest-path product-os-log-trace-tracing/Cargo.toml
cargo doc --release --manifest-path product-os-log-trace-tracing/Cargo.toml
```

## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

`product_os_monitoring_default_policy` maps numeric probe samples to Debug and failed
or partial probes to Warn, retaining resource, stage, reason, reviewed explanation,
and the count of valid measurements already emitted. The default server resolver
also includes these monitoring policies for command-control's periodic sampler.
Custom resolvers can explicitly delegate monitoring codes to this helper. Partial
samples do not contain a fabricated zero or percentage for an unavailable probe.


Model experiment consumers can use `product_os_models_default_policy` directly or inherit it through `product_os_server_default_policy`. It preserves reasons, explanations, typed causes, stage, metric count, step, finite-value status and duration. Submission/store acknowledgment/epoch request events are Debug, dropped or interrupted writes are Warn, and store failures are Error. The mapping does not install a subscriber or propagate a producer hook.

`product_os_browser_proxy_default_policy` provides the Browser and Proxy event
mapping shared with Agents Browser. `product_os_server_default_policy` delegates
to it, allowing embedding hosts such as Crawler to retain those dependency fields
instead of reporting known events as unmapped. Hosts can resolve overrides first,
then delegate. The shared mapping preserves the browser host's existing levels
and explicit allowlists; it adds no producer dependency to the adapter library.
# Event outcome metadata

The tracing adapter includes the producer's `outcome_class` as a structured
field. The value is `unclassified` for legacy descriptors. Consumers still
select severity and allowed event attributes.
