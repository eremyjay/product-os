# Product OS Log Trace

[![Crates.io](https://img.shields.io/crates/v/product-os-log-trace)](https://crates.io/crates/product-os-log-trace)
[![Documentation](https://docs.rs/product-os-log-trace/badge.svg)](https://docs.rs/product-os-log-trace)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-log-trace)

Product OS Log Trace provides a typed event contract for Product OS crates. Producers describe stable event codes and allowed fields. Consuming applications provide hooks that decide how validated events are logged, sampled, routed, or stored.

## Feature flags

| Feature | Default | Description |
|---------|---------|-------------|
| `std` | Yes | Enables standard-library support and the optional allocation-backed hook APIs. |
| `alloc` | No | Enables `Arc`-backed and composite hooks. Disable default features without this feature for allocator-free `no_std` use with static hooks. |
| `diagnostics` | No | Bounded diagnostic reports. |
| `tracing` | No | Rust tracing event adapter, policy resolvers and dispatch monitor. Requires std. |
| `spans` | No | Backend-independent spans. Requires alloc and supports no_std. |
| `opentelemetry` | No | OpenTelemetry bridge and W3C context helpers. Enables tracing and spans. |

Span support does not install a global provider or enable an exporter. An
unfinished owned span ends as interrupted when dropped. Use `scope_future` to
scope a future while retaining the span for subsequent work such as a response
body. Hosts decide which remote contexts and destinations to trust.

## Diagnostic visibility and masking

`DiagnosticText` carries bounded, unreviewed text when a descriptor explicitly
declares a diagnostic field. Exporters pass it through by default. Messages can
contain credentials or personal information. Hosts should configure and test
masking before sending logs or traces to external systems.

Enable the `masking` feature to compile reusable rules with `MaskingPolicy`.
`MaskRule::new` accepts a regex, an optional field name, a capture index and a
`MaskAction`. `Partial` keeps the configured leading and trailing Unicode
characters and masks the middle. Short values are fully masked. `Redact`
replaces the entire capture. Rules run in order and operate on the previous
rule's output. A configured policy replaces oversized inputs or outputs with
`[REDACTED]` above 64 KiB. Matching is limited to 64 rules.

Use `with_masking` on `TracingEventHook`, `JsonLinesHook` or
`BufferedJsonLinesHook`. For OpenTelemetry spans use `MaskedTracingSpanHook`.
The default policy has no rules. Pattern matching cannot guarantee removal of
all sensitive values. Structured fields must still be selected by the host.

## Installation

```toml
[dependencies]
product-os-log-trace = "0.0.10"
```

## Documentation

Full API documentation is available at [docs.rs/product-os-log-trace](https://docs.rs/product-os-log-trace).

## Usage

Define a static event descriptor with a stable code and explicit field schema. Emit it through a `LogTrace` handle. The consumer controls the handling policy.

Use `EventDescriptor::with_outcome(EventOutcome::Failed)` or another `EventOutcome` to
record the producer's operational classification. Use `Observed` for measurements without
a terminal result and `Contextual` when the descriptor's fields distinguish multiple
outcomes. The constructor keeps legacy descriptors `Unclassified` until their producers
migrate.

Consumers can use the classification when reviewing policies and still choose severity.
Code that constructs `EventDescriptor` with a struct literal must supply the new `outcome`
field. Exhaustive matches on `EventOutcome` need updating when new variants are
introduced.

## Overview

Log Trace keeps event meaning and data shape in producer code while leaving message text, severity, redaction, sampling, and storage to the consuming application.

## Features

- Stable producer-owned event codes and lifecycle descriptions
- Typed, allowlisted event fields with required-field and categorical-value validation
- Consumer-provided `EventHook` implementations and composite hooks
- Static hooks and a no-op handle for allocator-free or unobserved paths
- allocator-free `no_std` support with static hooks when default features and `alloc` are disabled

## Quick start

```rust
use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, FieldDescriptor, FieldValue, LogTrace,
};

static FIELDS: [FieldDescriptor; 1] = [FieldDescriptor::code_with_values(
    "operation",
    &["completed"],
    "Stable operation outcome.",
)
.required()];

static EVENT: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.example.operation"),
    "An example operation completed.",
    "After the operation succeeds.",
    &FIELDS,
);

fn emit_event() -> Result<(), product_os_log_trace::DispatchError> {
    let event = Event::new(
        &EVENT,
        &[EventField::new("operation", FieldValue::Code("completed"))],
    );
    LogTrace::noop().emit(&event)
}
```

## Failure detail

Keep `reason` as a stable category for filtering and aggregation. Add a required
`FieldDescriptor::explanation("explanation", "Reviewed failure detail and hints")`
when an event needs a human-readable explanation. Construct its value with
`FieldValue::Explanation(Explanation::from_reviewed(text)?)` after reviewing the
text at the producer boundary. Runtime strings are supported. They need not be
`'static`.

An explanation is limited to 1024 UTF-8 bytes. Truncation is visible through
`is_truncated()`. Empty text, control characters, and bidirectional formatting controls
are rejected. `Debug` reports metadata only. This is shape validation, not secret
detection: never pass an arbitrary error's `to_string()` directly.

Classify typed errors and build useful explanations from reviewed facts. Label possible
causes as hints rather than claiming an unverified root cause.

Consumers must explicitly allow the explanation field. `EventField<'a>` and
`FieldValue<'a>` borrow the explanation until synchronous dispatch finishes.
Hooks that queue events must copy approved fields into their own bounded storage.

## Source-code hints

`FieldDescriptor::code_location` and `FieldValue::CodeLocation` carry an
explicitly allowlisted source pointer: component, crate-relative Rust path,
line, and column. `CodeLocation::new` validates bounded producer-owned values.
It rejects absolute paths, traversal, URL syntax, and controls.

`CodeLocation::from_compiler_location` can remove the producer's exact
`CARGO_MANIFEST_DIR` prefix from trusted compiler metadata. It does not guess where a
crate begins. Unknown absolute or remapped paths are omitted by callers rather than
exposed.

`#[track_caller]` on synchronous producer helpers can keep the useful originating branch
instead of pointing every record at the logging helper. Async boundaries need explicit
source context when that origin is lost. These pointers identify code, not runtime files,
and do not capture stack traces.

## Correlation

`LogTrace::with_context` attaches request and trace identifiers to a handle
and its subsequent clones. Explicit identifiers on an event take precedence.
Pass the scoped handle to spawned work when that work belongs to the same
operation. Existing clones are unaffected by later changes to the handle.

## Dispatch health

On targets with pointer-width atomics, hosts can attach counters before sharing
or injecting a handle:

```rust
use product_os_log_trace::LogTrace;
let (log_trace, counters) = LogTrace::noop().with_statistics();
// Inject log_trace (and its clones) into producers.
let snapshot = counters.snapshot();
assert_eq!(snapshot.invalid_schema, 0);
assert_eq!(snapshot.hook_failed, 0);
```
`with_statistics` requires `alloc`. Allocator-free hosts can use static
`DispatchCounters::new()` storage and `with_static_statistics`. Counters survive cloning
and composition, saturate at `usize::MAX`, and record no event values. Each observed
handle counts its own boundary. Do not sum parent and child counters as if they
represented distinct events.

They count schema rejection before dispatch and hook-returned failure even when a producer
ignores `emit`'s result. A successful dispatch is not proof of durable storage. An
explicit no-op hook also returns success.

Inspect snapshots through a host-owned health or metrics path. The counters do
not automatically emit diagnostics or invoke callbacks. When reporting a failed
hook, bypass that hook to avoid recursive failure. Attach counters before
cloning. Existing clones keep their original observation configuration.

## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
## Optional exception diagnostics

Enable the opt-in `diagnostics` feature for bounded raw reports, a host-owned
`DiagnosticProcessor`, and a restricted `DiagnosticSink`. The feature requires
allocation but supports `no_std`. It is not enabled by `std` or default features.
It adds no storage, wire serializer, sanitizer, or subscriber automatically.

`RawDiagnosticReport::validate` checks V1, text/count limits, and timestamp skew.
HTTP hosts must enforce the encoded body limit before decoding and apply their
own authentication, origin, and rate limits. Client identifiers remain hints.
The host supplies authoritative `DiagnosticContext` separately. Raw reports have
no Debug, Display, or serialization implementation and cannot be passed to sinks.

The host processor returns reviewed text, optional stack rendering, and normalized
first-party frames. The pipeline checks output bounds, control characters, and relative
frame paths, then privately constructs `SanitizedDiagnosticReport`.

These structural checks do **not** prove redaction: the host processor must remove secrets
and personal data, reject unknown content when needed, and compute any text-derived
fingerprint using its approved keyed-digest implementation.

`diagnostics::submit` calls the processor and sink once. After storage it emits
`product_os.diagnostics.exception.accepted` with a host-owned report ID, approved
level/source, counts, and optional fingerprint. Message, stack, and route text never enter
that ordinary event. `StoredDiagnostic::summary_delivery` reports hook failure separately
from storage success.

Do not retry storage solely because the summary hook failed. Sink failure is not proof
that no write occurred.

With `std`, `RawDiagnosticInput::capture_rust_backtrace` accepts an explicit Disabled,
Environment, or Force policy. It captures the reporting call site, not a historical error
site, and bounds the UTF-8 rendering. Captured symbols and paths are still untrusted input
requiring host processing. No stack is captured automatically.

Hosts own retention, access control, source maps, and serialization of sanitized reports.

## Distributed tracing

Events remain independently useful with or without spans. Enable `tracing` to
use `product_os_log_trace::tracing` for the former adapter API. Enable
`opentelemetry` for `product_os_log_trace::opentelemetry` and the span bridge.
The library installs no subscriber, SDK or exporter.

The host installs a `tracing-opentelemetry` layer with its own SDK provider. Use
`SpanTrace::new(TracingSpanHook)` or the `start_span` helper to create operations. Scope
synchronous work with `in_scope`, asynchronous work with `instrument_result` or
`instrument`, and streaming work with `scope_future` and an explicit end.

Each poll restores the previous context. Dropping an unfinished span ends it as
interrupted, including during unwinding. Use `instrument_with` for non-Result outcomes. A
no-op backend has no distributed context and leaves business results unchanged.

Capture `Span::context()` before spawning and pass it as the explicit parent when creating
a span in the task. Use `SpanTrace::start_linked` for independent work that is causally
related. Backends may decline links. Limit links to eight. Span attributes must have a
declared schema.

Prefer finite allowlists for categorical attributes. Free-form explanations and identifiers
are rejected. Explicit diagnostic text can be recorded and requires a host masking policy. Avoid credentials, identities, raw URLs, SQL, payloads and error text.

`extract` accepts validated version-zero W3C headers and `inject` formats a valid context.
Treat incoming context as untrusted correlation metadata. The host decides which peers to
trust. Existing explicit event trace IDs take precedence. The adapter omits an active span
ID when its trace ID differs.

Tracing events are delivered through the host subscriber and do not become OpenTelemetry
log records automatically. Configure audit delivery independently of trace sampling and
export.

Host applications configure the SDK, sampling, resource identity, OTLP HTTP transport and shutdown.

The crate requires Rust 1.85 or newer, as declared in Cargo.toml. OpenTelemetry dependency requirements may vary with resolved versions. The span feature requires alloc.

## Production output and health

Enable `tracing` for the tracing adapter or JSON lines output. Tracing keeps
its existing JSON attribute field for subscriber compatibility. JSON lines
exports approved attributes as native JSON values, with separate correlation
fields. Measurements include their unit. Unreviewed diagnostic text is exported only when explicitly selected.
The default masking policy passes text through. Configure and test masking
rules before enabling diagnostic fields in production.

```rust,ignore
use product_os_log_trace::{json_lines::BufferedJsonLinesHook, tracing::{EventLevel, EventPolicy}, LogTrace};

let (hook, controller) = BufferedJsonLinesHook::new(
    "my-service", std::io::stdout(), 1024,
    |event| match event.descriptor.code.as_str() {
        "product_os.example.operation" =>
            Some(EventPolicy::new(EventLevel::Info, "Operation completed", &["operation"])),
        _ => None,
    },
)?;
let trace = LogTrace::new(hook);
// Pass trace to producers. Inspect controller.snapshot() through a separate health path.
controller.flush()?;
controller.shutdown()?;
```

The bounded writer rejects records when its queue is full or closed.
`snapshot` reports pending, dropped, written and writer-error counts.
`flush` waits for previously accepted records and reports errors since the
previous flush. A successful write or flush does not establish durable storage.
Shutdown drains accepted records and joins the writer. Dropping the controller
also waits for shutdown. Use a separate durable audit pipeline where required.

`LogTrace::with_statistics` reports hook returns and schema failures.
`SpanTrace::with_statistics` reports accepted starts, invalid schemas, missing
backends and declined starts. A declined span can reflect sampling. Attach
counters before cloning handles and monitor them independently of log output.

## Correlation and detail

`EventContext` carries request, trace, span and local operation IDs. Use
`EventContext::default()` for unspecified fields. Operation IDs remain
independent of distributed trace IDs. A span default is not inherited across
different traces. Use `SpanContext::apply_to` to attach a span's identifiers.

Producers can call `LogTrace::enabled` with a `DetailLevel` before preparing
expensive optional detail. This is an advisory interest check. Event-aware
resolvers can select severity and fields based on validated outcome fields.
Routine source locations can be suppressed by policy and enabled for focused
investigation. `CodeLocation::caller` captures a crate-relative caller location
when given the producer's manifest directory.

Use `FieldDescriptor::route_template` and `RouteTemplate::new` for a
registered route pattern. The constructor bounds and checks its syntax.
Producers must supply registration metadata and exclude concrete request paths.

## Metrics

The `metrics` module defines unit-checked counters, cumulative counters, gauges
and histograms. Dimensions require booleans or finite categorical allowlists.
`MetricTrace` validates observations before calling the host hook. Enable
`opentelemetry-metrics` to use `metrics::opentelemetry::OpenTelemetryMetricHook`
with a host-owned meter. Cumulative observations are converted to increments
per dimension set, with decreases treated as resets. Use a separate hook for
independent sources with identical names and dimensions. Hosts own aggregation,
export and shutdown.
