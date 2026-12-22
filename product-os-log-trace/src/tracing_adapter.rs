#![warn(missing_docs)]
#![forbid(unsafe_code)]

//! Optional adapter from consumer-defined Product OS event policies to a
//! consumer-installed `tracing` subscriber.
//!
//! Producers still depend only on `product-os-log-trace`. The application
//! supplies each event's level, message, and field allowlist, and installs
//! whatever subscriber and output sink it needs.

use crate::{DetailLevel, EmitError, Event, EventHook, FieldValue, Identifier};
use serde_json::{Map, Value};
use std::sync::Arc;

/// Severity selected by the consuming application for one event code.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EventLevel {
    /// A failure that needs investigation.
    Error,
    /// A rejected or recoverable condition that may need attention.
    Warn,
    /// A successful operation or useful service state.
    Info,
    /// Diagnostic detail useful during development or focused investigation.
    Debug,
    /// Fine-grained diagnostic detail.
    Trace,
}

/// Consumer-owned rendering and field policy for an event code.
#[derive(Clone, Copy, Debug)]
pub struct EventPolicy {
    /// Severity at which the event is emitted.
    pub level: EventLevel,
    /// Message selected by the consuming application.
    pub message: &'static str,
    /// Field keys that the consuming application permits in this record.
    pub fields: &'static [&'static str],
}

impl EventPolicy {
    /// Creates a policy for one stable event code.
    pub const fn new(
        level: EventLevel,
        message: &'static str,
        fields: &'static [&'static str],
    ) -> Self {
        Self {
            level,
            message,
            fields,
        }
    }
}

type CodeResolver = dyn Fn(&str) -> Option<EventPolicy> + Send + Sync + 'static;
type EventResolver = dyn for<'a> Fn(&Event<'a>) -> Option<EventPolicy> + Send + Sync + 'static;

enum PolicyResolver {
    Code(Arc<CodeResolver>),
    Event(Arc<EventResolver>),
}

/// A consumer's deliberate decision to omit a declared producer field.
#[derive(Clone, Copy, Debug)]
pub struct FieldSuppression {
    /// Declared producer field key.
    pub key: &'static str,
    /// Reviewable justification for withholding the field.
    pub rationale: &'static str,
}

/// Policy coverage failure. Values contain schema keys, never event payloads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PolicyCoverageError {
    /// No policy exists for the producer event.
    UnmappedEvent,
    /// The policy selects a key absent from the producer schema.
    UnknownField(&'static str),
    /// A selected field appears twice.
    DuplicateField(&'static str),
    /// A declared field is neither exported nor explicitly suppressed.
    MissingField(&'static str),
    /// A suppression is unknown, duplicated, exported, or lacks a justification.
    InvalidSuppression(&'static str),
}

/// Checks a host policy against a producer descriptor and explicit omissions.
///
/// Hosts should call this for every descriptor in each consumed manifest in
/// their coverage tests or startup validation. This function never emits logs.
pub fn validate_policy_coverage(
    descriptor: &crate::EventDescriptor,
    policy: Option<EventPolicy>,
    suppressions: &[FieldSuppression],
) -> Result<(), PolicyCoverageError> {
    let policy = policy.ok_or(PolicyCoverageError::UnmappedEvent)?;
    for (index, key) in policy.fields.iter().enumerate() {
        if !descriptor.fields.iter().any(|field| field.key == *key) {
            return Err(PolicyCoverageError::UnknownField(key));
        }
        if policy.fields[..index].contains(key) {
            return Err(PolicyCoverageError::DuplicateField(key));
        }
    }
    for (index, omission) in suppressions.iter().enumerate() {
        if omission.rationale.trim().is_empty()
            || !descriptor
                .fields
                .iter()
                .any(|field| field.key == omission.key)
            || policy.fields.contains(&omission.key)
            || suppressions[..index]
                .iter()
                .any(|prior| prior.key == omission.key)
        {
            return Err(PolicyCoverageError::InvalidSuppression(omission.key));
        }
    }
    for field in descriptor.fields {
        if !policy.fields.contains(&field.key)
            && !suppressions
                .iter()
                .any(|omission| omission.key == field.key)
        {
            return Err(PolicyCoverageError::MissingField(field.key));
        }
    }
    Ok(())
}

/// Consumer-configured hook that forwards approved events to `tracing`.
///
/// This adapter does not install a global subscriber. The host application
/// owns and initializes its subscriber, and the supplied resolver owns event
/// severity, message, and attribute policy.
pub struct TracingEventHook {
    service: &'static str,
    resolver: PolicyResolver,
    detail: DetailLevel,
    #[cfg(feature = "masking")]
    masking: crate::masking::MaskingPolicy,
}

impl TracingEventHook {
    /// Creates an adapter with a service name and consumer-owned event policy.
    pub fn new<F>(service: &'static str, resolver: F) -> Self
    where
        F: Fn(&str) -> Option<EventPolicy> + Send + Sync + 'static,
    {
        Self {
            service,
            resolver: PolicyResolver::Code(Arc::new(resolver)),
            detail: DetailLevel::Verbose,
            #[cfg(feature = "masking")]
            masking: Default::default(),
        }
    }

    /// Resolve policy using the complete validated event, including its outcome fields.
    pub fn new_event_aware<F>(service: &'static str, resolver: F) -> Self
    where
        F: for<'a> Fn(&Event<'a>) -> Option<EventPolicy> + Send + Sync + 'static,
    {
        Self {
            service,
            resolver: PolicyResolver::Event(Arc::new(resolver)),
            detail: DetailLevel::Verbose,
            #[cfg(feature = "masking")]
            masking: Default::default(),
        }
    }

    /// Set the highest detail level requested by this consumer.
    /// Producers consult this through `LogTrace::enabled` before preparing optional events.
    pub fn with_detail_level(mut self, detail: DetailLevel) -> Self {
        self.detail = detail;
        self
    }

    /// Apply host-configured masking to message and selected string attributes.
    #[cfg(feature = "masking")]
    pub fn with_masking(mut self, masking: crate::masking::MaskingPolicy) -> Self {
        self.masking = masking;
        self
    }
}

#[path = "tracing_adapter/policy_data.rs"]
mod policy_data;
pub use policy_data::*;
#[path = "tracing_adapter/policy_network.rs"]
mod policy_network;
pub use policy_network::*;
#[path = "tracing_adapter/policy_content.rs"]
mod policy_content;
pub use policy_content::*;
#[path = "tracing_adapter/policy_requests.rs"]
mod policy_requests;
pub use policy_requests::*;
#[path = "tracing_adapter/policy_operations.rs"]
mod policy_operations;
pub use policy_operations::*;
#[path = "tracing_adapter/policy_server.rs"]
mod policy_server;
pub use policy_server::*;
#[path = "tracing_adapter/policy_auth_agents.rs"]
mod policy_auth_agents;
pub use policy_auth_agents::*;

/// Builds a baseline tracing hook for Product OS Server lifecycle events.
///
/// The host still owns subscriber installation and filtering. Use this helper
/// only when its generic messages and levels suit the application; richer
/// applications should construct a [`TracingEventHook`] with their own policy.
pub fn product_os_server_default_hook(service: &'static str) -> crate::LogTrace {
    crate::LogTrace::new(TracingEventHook::new(
        service,
        product_os_server_default_policy,
    ))
}

/// Observes dispatch failures without routing health reports through Log Trace.
///
/// The worker reports counter changes periodically. Dropping the guard stops
/// the worker and reports any remaining changes.
pub struct DispatchMonitor {
    service: &'static str,
    counters: Arc<crate::DispatchCounters>,
    stop: Arc<(std::sync::Mutex<bool>, std::sync::Condvar)>,
    worker: Option<std::thread::JoinHandle<crate::DispatchSnapshot>>,
}

impl DispatchMonitor {
    /// Start a monitor for an observed handle. A zero interval disables the
    /// worker and reports a warning. Worker creation failures are also reported.
    pub fn start(
        service: &'static str,
        counters: Arc<crate::DispatchCounters>,
        interval: std::time::Duration,
    ) -> Self {
        let stop = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let worker = if interval.is_zero() {
            ::tracing::warn!(target: "product_os::log_trace", service, "Dispatch monitor interval must be nonzero");
            None
        } else {
            let worker_stop = Arc::clone(&stop);
            let worker_counters = Arc::clone(&counters);
            let dispatcher = ::tracing::dispatcher::get_default(Clone::clone);
            match std::thread::Builder::new()
                .name("log-trace-health".into())
                .spawn(move || {
                    ::tracing::dispatcher::with_default(&dispatcher, || {
                        let mut previous = crate::DispatchSnapshot::default();
                        let (lock, condition) = &*worker_stop;
                        let mut stopped = lock.lock().unwrap_or_else(|error| error.into_inner());
                        loop {
                            let (next, timeout) = condition
                                .wait_timeout_while(stopped, interval, |stopped| !*stopped)
                                .unwrap_or_else(|error| error.into_inner());
                            stopped = next;
                            if *stopped {
                                return previous;
                            }
                            if timeout.timed_out() {
                                let current = worker_counters.snapshot();
                                report_dispatch_health(service, previous, current);
                                previous = current;
                            }
                        }
                    })
                }) {
                Ok(worker) => Some(worker),
                Err(_) => {
                    ::tracing::warn!(target: "product_os::log_trace", service, "Dispatch monitor worker could not start");
                    None
                }
            }
        };
        Self {
            service,
            counters,
            stop,
            worker,
        }
    }
}

impl Drop for DispatchMonitor {
    fn drop(&mut self) {
        let (lock, condition) = &*self.stop;
        *lock.lock().unwrap_or_else(|error| error.into_inner()) = true;
        condition.notify_one();
        let previous = self
            .worker
            .take()
            .and_then(|worker| worker.join().ok())
            .unwrap_or_default();
        report_dispatch_health(self.service, previous, self.counters.snapshot());
    }
}

fn report_dispatch_health(
    service: &'static str,
    previous: crate::DispatchSnapshot,
    current: crate::DispatchSnapshot,
) {
    if current.invalid_schema == previous.invalid_schema
        && current.hook_failed == previous.hook_failed
    {
        return;
    }
    ::tracing::error!(
        target: "product_os::log_trace",
        service,
        event_code = "product_os.log_trace.dispatch.failed",
        invalid_schema = current.invalid_schema,
        hook_failed = current.hook_failed,
        new_invalid_schema = current.invalid_schema.saturating_sub(previous.invalid_schema),
        new_hook_failed = current.hook_failed.saturating_sub(previous.hook_failed),
        "Logging dispatch failed. Inspect producer schemas and consumer hook availability"
    );
}

/// Create the baseline server hook and its independent dispatch monitor.
pub fn product_os_server_observed_hook(
    service: &'static str,
) -> (crate::LogTrace, DispatchMonitor) {
    let (trace, counters) = product_os_server_default_hook(service).with_statistics();
    let monitor = DispatchMonitor::start(service, counters, std::time::Duration::from_secs(60));
    (trace, monitor)
}

impl EventHook for TracingEventHook {
    fn enabled(&self, descriptor: &crate::EventDescriptor, detail: DetailLevel) -> bool {
        if detail > self.detail {
            return false;
        }
        match &self.resolver {
            PolicyResolver::Code(resolve) => resolve(descriptor.code.as_str())
                .map(|policy| level_enabled(policy.level))
                .unwrap_or(true),
            // An event-aware resolver needs the actual fields to decide.
            PolicyResolver::Event(_) => true,
        }
    }

    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        let code = event.descriptor.code.as_str();
        let outcome_class = event.descriptor.outcome.as_str();
        let policy = match &self.resolver {
            PolicyResolver::Code(resolve) => resolve(code),
            PolicyResolver::Event(resolve) => resolve(event),
        };
        let mapped = policy.is_some();
        let policy = policy.unwrap_or(EventPolicy::new(
            EventLevel::Error,
            "Unmapped structured event code",
            &[],
        ));
        // Global level filtering is safe for every callsite. The event macro
        // evaluates attribute serialization only when its own callsite is enabled.
        if !level_enabled(policy.level) {
            return if mapped { Ok(()) } else { Err(EmitError) };
        }
        let request_id = event.context.request_id.map(identifier_hex);
        #[cfg(feature = "masking")]
        let message = self.masking.apply("message", policy.message);
        #[cfg(feature = "masking")]
        let message_masked = message.masked || message.redacted;
        #[cfg(feature = "masking")]
        let message = message.text;
        #[cfg(not(feature = "masking"))]
        let message = policy.message;
        #[cfg(not(feature = "masking"))]
        let message_masked = false;
        let (attributes, attributes_masked) = attributes_json(event, policy.fields, self);
        let operation_id = event.context.operation_id.map(identifier_hex);
        #[cfg(feature = "opentelemetry")]
        let (trace_id, span_id) = {
            let active = crate::opentelemetry::current_context();
            let trace = event
                .context
                .trace_id
                .or_else(|| active.as_ref().map(|c| c.trace_id()));
            let span = active
                .as_ref()
                .filter(|c| Some(c.trace_id()) == trace)
                .map(|c| {
                    c.span_id()
                        .bytes()
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>()
                });
            let span = event
                .context
                .span_id
                .filter(|_| trace.is_some())
                .map(|id| id.bytes().iter().map(|b| format!("{b:02x}")).collect())
                .or(span);
            (trace.map(identifier_hex), span)
        };
        #[cfg(not(feature = "opentelemetry"))]
        let (trace_id, span_id) = (
            event.context.trace_id.map(identifier_hex),
            event
                .context
                .span_id
                .filter(|_| event.context.trace_id.is_some())
                .map(|id| {
                    id.bytes()
                        .iter()
                        .map(|b| format!("{b:02x}"))
                        .collect::<String>()
                }),
        );

        macro_rules! emit_fields {
            ($level:expr, $($extra:tt)*) => {
                ::tracing::event!(
                    target: "product_os::log_trace",
                    $level,
                    service = self.service,
                    event_code = code,
                    outcome_class,
                    message = %message,
                    masking_applied = message_masked || attributes_masked,
                    registry_mapped = mapped,
                    request_id = ?request_id,
                    trace_id = ?trace_id,
                    operation_id = ?operation_id,
                    $($extra)*
                    attributes = %attributes,
                )
            };
        }
        macro_rules! emit_event { ($level:expr) => { emit_fields!($level, span_id = ?span_id,) }; }
        match policy.level {
            EventLevel::Error => emit_event!(::tracing::Level::ERROR),
            EventLevel::Warn => emit_event!(::tracing::Level::WARN),
            EventLevel::Info => emit_event!(::tracing::Level::INFO),
            EventLevel::Debug => emit_event!(::tracing::Level::DEBUG),
            EventLevel::Trace => emit_event!(::tracing::Level::TRACE),
        }
        if mapped {
            Ok(())
        } else {
            // The safe fallback record is useful, but no consumer policy
            // handled this event. Let an observed host count the failure.
            Err(EmitError)
        }
    }
}

fn level_enabled(level: EventLevel) -> bool {
    match level {
        EventLevel::Error => ::tracing::level_enabled!(::tracing::Level::ERROR),
        EventLevel::Warn => ::tracing::level_enabled!(::tracing::Level::WARN),
        EventLevel::Info => ::tracing::level_enabled!(::tracing::Level::INFO),
        EventLevel::Debug => ::tracing::level_enabled!(::tracing::Level::DEBUG),
        EventLevel::Trace => ::tracing::level_enabled!(::tracing::Level::TRACE),
    }
}

fn attributes_json(event: &Event<'_>, fields: &[&str], hook: &TracingEventHook) -> (String, bool) {
    #[allow(unused_mut)]
    let mut attributes = event_attributes(event, fields);
    #[cfg(feature = "masking")]
    let masked = mask_attributes(&hook.masking, &mut attributes).applied();
    #[cfg(not(feature = "masking"))]
    let (masked, _) = (false, hook);
    (
        serde_json::to_string(&Value::Object(attributes)).unwrap_or_else(|_| "{}".into()),
        masked,
    )
}

/// Apply a masking policy to selected JSON attributes.
#[cfg(feature = "masking")]
pub fn mask_attributes(
    policy: &crate::masking::MaskingPolicy,
    attributes: &mut Map<String, Value>,
) -> crate::masking::MaskingReport {
    let mut report = crate::masking::MaskingReport::default();
    for (key, value) in attributes {
        report.merge(crate::masking::mask_json(policy, key, value));
    }
    report
}

/// Convert only the selected event fields to JSON for a consumer's output sink.
pub fn event_attributes(event: &Event<'_>, allowed_fields: &[&str]) -> Map<String, Value> {
    let mut attributes = Map::new();
    for field in event
        .fields
        .iter()
        .filter(|field| allowed_fields.contains(&field.key))
    {
        attributes.insert(field.key.to_owned(), field_value_json(field.value));
    }
    attributes
}

fn field_value_json(value: FieldValue<'_>) -> Value {
    match value {
        FieldValue::RouteTemplate(value) => Value::String(value.as_str().to_owned()),
        FieldValue::Signed(value) => value.into(),
        FieldValue::Measurement(value) => serde_json::json!({
            "value": value.value(), "unit": value.unit().as_str()
        }),
        FieldValue::TimestampMicros(value) => value.into(),
        FieldValue::Explanation(value) => serde_json::json!({
            "text": value.as_str(),
            "truncated": value.is_truncated(),
        }),
        FieldValue::DiagnosticText(value) => serde_json::json!({
            "text": value.as_str(), "truncated": value.is_truncated(),
        }),
        FieldValue::CodeLocation(value) => serde_json::json!({
            "component": value.component(), "path": value.path(),
            "line": value.line(), "column": value.column(),
        }),
        FieldValue::Code(value) => Value::String(value.to_owned()),
        FieldValue::Id(value) => Value::String(value.to_string()),
        FieldValue::Identifier(value) => Value::String(identifier_hex(value)),
        FieldValue::Count(value) | FieldValue::DurationMs(value) => value.into(),
        FieldValue::StatusCode(value) => value.into(),
        FieldValue::Bool(value) => value.into(),
    }
}

fn identifier_hex(identifier: Identifier) -> String {
    identifier
        .0
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
