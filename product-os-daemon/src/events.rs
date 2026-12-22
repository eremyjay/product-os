//! Structured daemon job-store event contracts. Hosts select severity and fields.

use product_os_log_trace::{EventCode, EventDescriptor, FieldDescriptor};

/// Fields shared by job-store diagnostic events.
pub const STORE_KEYS: &[&str] = &[
    "operation",
    "stage",
    "reason",
    "explanation",
    "outcome",
    "confirmed_steps",
    "skipped_count",
    "duration_ms",
    "cause_reason",
];

static STORE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Job-store operation.").required(),
    FieldDescriptor::code("stage", "Last observed storage stage.").required(),
    FieldDescriptor::code("reason", "Reviewed result category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed outcome and recovery guidance.")
        .required(),
    FieldDescriptor::code("outcome", "Failed, rejected, degraded or unconfirmed.").required(),
    FieldDescriptor::count(
        "confirmed_steps",
        "Write or deletion steps that returned successfully.",
    )
    .required(),
    FieldDescriptor::count("skipped_count", "Unreadable or invalid records skipped.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed operation time.").required(),
    FieldDescriptor::code(
        "cause_reason",
        "Typed I/O or serialization category when available.",
    ),
];

/// A job-store operation failed.
pub static STORE_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.daemon.store.failed"),
    "Daemon job store failed",
    "A job-store operation failed at the recorded stage.",
    STORE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// A requested job was absent.
pub static STORE_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.daemon.store.rejected"),
    "Daemon job not found",
    "The requested job file was absent.",
    STORE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);
/// Some records were skipped while reading a job store.
pub static STORE_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.daemon.store.degraded"),
    "Daemon job store skipped records",
    "Invalid or unreadable records were skipped during a successful read.",
    STORE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);
/// A polled job-store operation ended before its result was observed.
pub static STORE_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.daemon.store.interrupted"),
    "Daemon job store result unobserved",
    "An operation ended before returning and storage effects may be unconfirmed.",
    STORE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// A job-store operation unwound.
pub static STORE_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.daemon.store.panicked"),
    "Daemon job store unwound",
    "An operation unwound before returning and storage effects may be unconfirmed.",
    STORE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// All job-store descriptors for host policy coverage.
pub static STORE_ALL: &[&EventDescriptor] = &[
    &STORE_FAILED,
    &STORE_REJECTED,
    &STORE_DEGRADED,
    &STORE_INTERRUPTED,
    &STORE_PANICKED,
];

/// Fields shared by daemon server lifecycle and transport events.
pub const SERVER_KEYS: &[&str] = &[
    "stage",
    "transport",
    "reason",
    "explanation",
    "outcome",
    "drain",
    "duration_ms",
    "cause_reason",
];

static SERVER_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("stage", "Last observed server stage.").required(),
    FieldDescriptor::code("transport", "Configured transport category.").required(),
    FieldDescriptor::code("reason", "Reviewed server outcome category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed outcome and recovery guidance.")
        .required(),
    FieldDescriptor::code("outcome", "Observed server outcome.").required(),
    FieldDescriptor::code("drain", "Observed job-drain state.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed observation time.").required(),
    FieldDescriptor::code("cause_reason", "Typed error category when available."),
];

/// The listener and PID file are ready.
pub static SERVER_READY: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.daemon.server.ready"),
    "Daemon server ready",
    "The listener and PID file were created successfully.",
    SERVER_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Succeeded);
/// The server returned after shutdown.
pub static SERVER_STOPPED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.daemon.server.stopped"),
    "Daemon server stopped",
    "The server returned after its shutdown sequence.",
    SERVER_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// A server or transport stage failed.
pub static SERVER_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.daemon.server.failed"),
    "Daemon server stage failed",
    "A server lifecycle or connection stage failed.",
    SERVER_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// Shutdown continued with reduced guarantees.
pub static SERVER_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.daemon.server.degraded"),
    "Daemon shutdown degraded",
    "Shutdown continued after a failure or drain timeout.",
    SERVER_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);
/// The server future ended before returning.
pub static SERVER_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.daemon.server.interrupted"),
    "Daemon server result unobserved",
    "The server ended before shutdown completion was observed.",
    SERVER_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// The server unwound before returning.
pub static SERVER_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.daemon.server.panicked"),
    "Daemon server unwound",
    "The server unwound before its result was observed.",
    SERVER_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// A connection failed after acceptance.
pub static SERVER_CONNECTION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.daemon.server.connection_failed"),
    "Daemon connection failed",
    "A single connection failed during request reading or response delivery.",
    SERVER_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// A connection supplied an invalid request frame.
pub static SERVER_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.daemon.server.rejected"),
    "Daemon request rejected",
    "A request frame could not be decoded.",
    SERVER_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);
/// All server lifecycle descriptors for host policy coverage.
pub static SERVER_ALL: &[&EventDescriptor] = &[
    &SERVER_READY,
    &SERVER_STOPPED,
    &SERVER_FAILED,
    &SERVER_DEGRADED,
    &SERVER_INTERRUPTED,
    &SERVER_PANICKED,
    &SERVER_CONNECTION_FAILED,
    &SERVER_REJECTED,
];


#[cfg(test)]
mod observability_policy_contract {
    use super::*;
    use product_os_log_trace::tracing::{product_os_server_default_policy, validate_policy_coverage};

    #[test]
    fn shared_policy_covers_compiled_descriptors() {
        for manifest in [SERVER_ALL, STORE_ALL] {
            for descriptor in manifest {
                let suppressions = &[];
                let policy = product_os_server_default_policy(descriptor.code.as_str());
                let result = validate_policy_coverage(descriptor, policy, suppressions);
                assert!(result.is_ok(), "{}: {result:?}", descriptor.code.as_str());
            }
        }
    }
}
