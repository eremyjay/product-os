//! Stable, bounded event contracts for sandbox runtime diagnostics.

use product_os_log_trace::{EventCode, EventDescriptor, FieldDescriptor};

const RESTRICTIONS: &[&str] = &[
    "network",
    "dns",
    "file_read",
    "file_write",
    "unix_sockets",
    "ipc",
    "device_access",
    "env_access",
    "filesystem_deny_rules",
    "network_deny_rules",
    "max_file_locks",
    "max_file_size",
    "max_open_files",
    "network_deny_rules_best_effort",
];

const DETAIL_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Stable diagnostic reason.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed human-readable detail and investigation hints.",
    )
    .required(),
    FieldDescriptor::code("stage", "Observed operation stage.").required(),
    FieldDescriptor::code("outcome", "Outcome established at this boundary.").required(),
];
const STREAM_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Stable stream termination reason.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed stream termination detail.").required(),
    FieldDescriptor::code("stage", "Observed stream boundary.").required(),
    FieldDescriptor::code("outcome", "Stream outcome at the gateway boundary.").required(),
    FieldDescriptor::count("chunks", "Chunks yielded to the HTTP response body.").required(),
    FieldDescriptor::count("bytes", "Bytes yielded to the HTTP response body.").required(),
];

const DECISION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Reviewed decision reason.").required(),
    FieldDescriptor::explanation("explanation", "Decision meaning and investigation hints.")
        .required(),
    FieldDescriptor::code("stage", "Observed decision boundary.").required(),
    FieldDescriptor::code("outcome", "Allowed, denied or failed decision.").required(),
    FieldDescriptor::code("category", "Access category without private targets.").required(),
    FieldDescriptor::code("rule_source", "Reviewed rule family, never the rule text.").required(),
];

const RESTRICTION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Stable diagnostic reason.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed human-readable detail and investigation hints.",
    )
    .required(),
    FieldDescriptor::code("stage", "Observed operation stage.").required(),
    FieldDescriptor::code("outcome", "Outcome established at this boundary.").required(),
    FieldDescriptor::code_with_values(
        "restriction",
        RESTRICTIONS,
        "Producer-owned sandbox restriction that the host cannot enforce at the OS layer.",
    ),
];
const EXECUTION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Stable diagnostic reason.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed human-readable detail and investigation hints.",
    )
    .required(),
    FieldDescriptor::code("stage", "Observed operation stage.").required(),
    FieldDescriptor::code("outcome", "Outcome established at this boundary.").required(),
    FieldDescriptor::boolean(
        "succeeded",
        "Whether the child process exited successfully.",
    ),
    FieldDescriptor::duration_ms("duration_ms", "Child process elapsed time in milliseconds."),
];
const CAPABILITY_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Stable diagnostic reason.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed human-readable detail and investigation hints.",
    )
    .required(),
    FieldDescriptor::code("stage", "Observed operation stage.").required(),
    FieldDescriptor::code("outcome", "Outcome established at this boundary.").required(),
    FieldDescriptor::boolean("seccomp_available", "Whether seccomp is available."),
    FieldDescriptor::boolean("landlock_available", "Whether Landlock is available."),
];

pub static CONFIGURATION_CONFLICT: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.configuration.permission_conflict"),
    "Sandbox permissions contain a conflicting configuration.",
    "During Sandbox construction when the producer detects a permission conflict.",
    DETAIL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);
pub static EXECUTION_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.execution.completed"),
    "A sandboxed child process completed.",
    "After the child process has exited and its result is finalized.",
    EXECUTION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
pub static POLICY_DENIED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.policy.denied"),
    "Sandbox policy denied a command request.",
    "After policy evaluation or an interactive prompt denies execution.",
    DECISION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);
pub static AUDIT_WRITE_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.audit.write_failed"),
    "A sandbox audit record could not be persisted.",
    "When writing a local sandbox audit record fails.",
    DETAIL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static OS_RESTRICTION_UNAVAILABLE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.os_restriction.unavailable"),
    "The operating system cannot enforce a configured sandbox restriction.",
    "During OS sandbox construction when a restriction falls back to software ACL checks or is unavailable.",
    RESTRICTION_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);
pub static LINUX_CAPABILITIES_DETECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.linux.capabilities.detected"),
    "Linux sandbox capabilities were detected.",
    "After probing seccomp and Landlock during OS sandbox construction.",
    CAPABILITY_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);
pub static GATEWAY_STARTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.gateway.started"),
    "The model sandbox gateway startup was requested.",
    "Before configuring the gateway client and listener; readiness is not established.",
    DETAIL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Started);
pub static GATEWAY_PROXY_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.gateway.proxy_failed"),
    "The model sandbox gateway could not proxy a request.",
    "When forwarding a request to the configured upstream fails.",
    DETAIL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static GATEWAY_STREAM_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.gateway.stream.completed"),
    "The gateway response stream reached its end.",
    "When the response body observes end of stream; peer receipt is unconfirmed.",
    STREAM_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
pub static GATEWAY_STREAM_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.gateway.stream.failed"),
    "The gateway response stream failed.",
    "When reading or filtering the upstream stream fails after response construction.",
    STREAM_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static GATEWAY_STREAM_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.gateway.stream.interrupted"),
    "The gateway response body stopped before reaching the end.",
    "When the response body is dropped before observing end of stream.",
    STREAM_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
pub static CONFIG_DISCOVERED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.configuration.discovered"),
    "A sandbox configuration file was discovered.",
    "When the CLI selects a discovered configuration file.",
    DETAIL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);
pub static SHELL_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.shell.completed"),
    "A sandboxed shell completed.",
    "After the shell child process exits.",
    DETAIL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

pub static EXECUTION_UNSUCCESSFUL: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.execution.unsuccessful"),
    "A sandbox child result reported an unsuccessful exit.",
    "After collecting a child result with a nonzero exit code.",
    EXECUTION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static SHELL_UNSUCCESSFUL: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.shell.unsuccessful"),
    "A sandbox shell exited unsuccessfully.",
    "After waiting for the shell returns an unsuccessful status.",
    DETAIL_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

const FAILURE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Process API mode.").required(),
    FieldDescriptor::code("reason", "Typed process failure category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed cause and investigation guidance.")
        .required(),
    FieldDescriptor::code(
        "stage",
        "Observed helper boundary, not an inferred driver phase.",
    )
    .required(),
    FieldDescriptor::code("outcome", "Returned failure or cancellation.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed process API call.").required(),
    FieldDescriptor::duration_ms("deadline_ms", "Reported wall or idle deadline."),
    FieldDescriptor::code("cause_reason", "Typed I/O kind without raw error text."),
    FieldDescriptor::count(
        "stdout_bytes",
        "Raw stdout bytes observed by the output reader before the report.",
    ),
    FieldDescriptor::count(
        "stderr_bytes",
        "Raw stderr bytes observed by the output reader before the report.",
    ),
];
pub static EXECUTION_PTY_TIMEOUT: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.execution.pty_timeout"),
    "A sandbox PTY execution reached its deadline.",
    "When the PTY helper returns a timeout result after attempting cleanup.",
    FAILURE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static EXECUTION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.execution.failed"),
    "A process helper returned an error.",
    "On failed process setup, launch or collection.",
    FAILURE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static EXECUTION_CANCELLED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.execution.cancelled"),
    "A process helper returned cancellation.",
    "When host cancellation is reported by the helper.",
    FAILURE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

pub static POLICY_ALLOWED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.policy.allowed"),
    "A software policy decision allowed a request.",
    "Before the requested execution or resource access.",
    DECISION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Succeeded);
pub static POLICY_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.policy.failed"),
    "The permission resolver returned an error.",
    "When a prompt error prevents a decision.",
    DECISION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

pub static POLICY_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.model_sandbox.policy.degraded"),
    "Policy allowed a request with incomplete component checks.",
    "When a network target is unparsed and existing policy still allows it.",
    DECISION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// Aggregate catalog used by host policy coverage checks.
pub static ALL: &[&EventDescriptor] = &[
    &CONFIGURATION_CONFLICT,
    &EXECUTION_COMPLETED,
    &POLICY_DENIED,
    &POLICY_ALLOWED,
    &POLICY_DEGRADED,
    &POLICY_FAILED,
    &AUDIT_WRITE_FAILED,
    &OS_RESTRICTION_UNAVAILABLE,
    &LINUX_CAPABILITIES_DETECTED,
    &GATEWAY_STARTED,
    &GATEWAY_PROXY_FAILED,
    &GATEWAY_STREAM_COMPLETED,
    &GATEWAY_STREAM_FAILED,
    &GATEWAY_STREAM_INTERRUPTED,
    &CONFIG_DISCOVERED,
    &SHELL_COMPLETED,
    &EXECUTION_PTY_TIMEOUT,
    &EXECUTION_FAILED,
    &EXECUTION_CANCELLED,
    &EXECUTION_UNSUCCESSFUL,
    &SHELL_UNSUCCESSFUL,
];


#[cfg(test)]
mod observability_policy_contract {
    use super::*;
    use product_os_log_trace::tracing::{product_os_server_default_policy, validate_policy_coverage};

    #[test]
    fn shared_policy_covers_compiled_descriptors() {
        for manifest in [ALL] {
            for descriptor in manifest {
                let suppressions = &[];
                let policy = product_os_server_default_policy(descriptor.code.as_str());
                let result = validate_policy_coverage(descriptor, policy, suppressions);
                assert!(result.is_ok(), "{}: {result:?}", descriptor.code.as_str());
            }
        }
    }
}
