//! Stable event contracts for VPN configuration and connection diagnostics.

use product_os_log_trace::{EventCode, EventDescriptor, FieldDescriptor};

const STAGE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("stage", "Observed configuration or connection stage.").required(),
    FieldDescriptor::code("reason", "Reviewed outcome or failure category.").required(),
    FieldDescriptor::code("outcome", "Observed local result.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Meaning and investigation hints without paths, credentials, or provider output.",
    )
    .required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Measured elapsed operation time when available.",
    ),
];
const FILE_COUNT_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("stage", "Observed configuration or connection stage.").required(),
    FieldDescriptor::code("reason", "Reviewed outcome or failure category.").required(),
    FieldDescriptor::code("outcome", "Observed local result.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Meaning and investigation hints without paths, credentials, or provider output.",
    )
    .required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Measured elapsed operation time when available.",
    ),
    FieldDescriptor::count(
        "file_count",
        "Discovered configurations, not successful updates.",
    )
    .required(),
];
const WAIT_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("stage", "Observed configuration or connection stage.").required(),
    FieldDescriptor::code("reason", "Reviewed outcome or failure category.").required(),
    FieldDescriptor::code("outcome", "Observed local result.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Meaning and investigation hints without paths, credentials, or provider output.",
    )
    .required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Measured elapsed operation time when available.",
    ),
    FieldDescriptor::count(
        "wait_seconds",
        "Measured elapsed startup wait, rounded down.",
    )
    .required(),
];

pub static CONFIGURATION_STAGE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.configuration.stage"),
    "VPN configuration processing reached a stage.",
    "While downloading, extracting, or normalizing provider configuration files.",
    STAGE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Observed);
pub static CONFIGURATION_FILES_FOUND: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.configuration.files_found"),
    "VPN configuration files were discovered.",
    "After the provider enumerates local configuration files.",
    FILE_COUNT_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Observed);
pub static CONFIGURATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.configuration.failed"),
    "VPN configuration processing failed.",
    "When a configuration update stage fails; path and provider error text are excluded.",
    STAGE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static CONFIGURATION_PATH_UNAVAILABLE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.configuration.path_unavailable"),
    "The configured VPN directory could not be created.",
    "When directory creation fails during VPN construction.",
    STAGE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static PROTOCOL_FALLBACK: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.protocol.fallback"),
    "An unresolved network protocol used the TCP fallback.",
    "When the producer receives the unresolved ANY protocol after configuration.",
    STAGE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);
pub static CONNECTION_STARTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.connection.started"),
    "A VPN connection attempt started.",
    "Immediately before launching the OpenVPN client.",
    STAGE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);
pub static CONNECTION_WAITING: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.connection.waiting"),
    "The VPN client has not completed its initialization handshake yet.",
    "After each bounded connection wait interval.",
    WAIT_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Started);
pub static CONNECTION_ESTABLISHED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.connection.established"),
    "The VPN client completed its initialization handshake.",
    "When the OpenVPN initialization marker is detected.",
    STAGE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Succeeded);
pub static CONNECTION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.connection.failed"),
    "The VPN connection could not be established.",
    "When the VPN client output stream fails or the connection timeout expires.",
    STAGE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

pub static ALL: &[&EventDescriptor] = &[
    &CONNECTION_ATTEMPT_FINISHED,
    &PROCESS_STATE,
    &REFRESH_COMPLETED,
    &REFRESH_FAILED,
    &REFRESH_INTERRUPTED,
    &CONNECTION_INTERRUPTED,
    &DISCONNECTED,
    &DISCONNECT_FAILED,
    &CONFIGURATION_STAGE,
    &CONFIGURATION_FILES_FOUND,
    &CONFIGURATION_FAILED,
    &CONFIGURATION_PATH_UNAVAILABLE,
    &PROTOCOL_FALLBACK,
    &CONNECTION_STARTED,
    &CONNECTION_WAITING,
    &CONNECTION_ESTABLISHED,
    &CONNECTION_FAILED,
];

pub static CONNECTION_ATTEMPT_FINISHED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.connection.attempt_finished"),
    "VPN connection attempt returned",
    "Measures the entire local attempt through provider return, including configuration selection. Initialization does not independently verify routing or DNS.",
    STAGE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Contextual);

pub static DISCONNECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.connection.disconnected"),
    "VPN process stopped",
    "Local child stopped or no owned child exists; routes and external VPNs are not verified.",
    STAGE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);
pub static DISCONNECT_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.connection.disconnect_failed"),
    "VPN process stop failed",
    "Local process termination could not be confirmed.",
    STAGE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

pub static CONNECTION_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.connection.interrupted"),
    "VPN initialization outcome unconfirmed",
    "Initialization scope ended before observing a result.",
    STAGE_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

const REFRESH_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("stage", "Observed configuration or connection stage.").required(),
    FieldDescriptor::code("reason", "Reviewed outcome or failure category.").required(),
    FieldDescriptor::code("outcome", "Observed local result.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Meaning and investigation hints without paths, credentials, or provider output.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Measured elapsed refresh time.").required(),
    FieldDescriptor::count(
        "discovered",
        "Files discovered before traversal completed or failed.",
    )
    .required(),
    FieldDescriptor::count("updated", "Normalization writes that returned success.").required(),
    FieldDescriptor::count("unchanged", "Files read that required no normalization.").required(),
];
pub static REFRESH_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.refresh.completed"),
    "VPN configuration refresh completed",
    "Partial normalization progress; not VPN readiness.",
    REFRESH_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Completed);
pub static REFRESH_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.refresh.failed"),
    "VPN configuration refresh incomplete",
    "Partial normalization progress; not VPN readiness.",
    REFRESH_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);
pub static REFRESH_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.refresh.interrupted"),
    "VPN configuration refresh outcome unconfirmed",
    "Partial normalization progress; not VPN readiness.",
    REFRESH_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

pub static PROCESS_STATE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.vpn.process.state"),
    "VPN owned-process state observed",
    "Owned child liveness or exit observation, not tunnel health.",
    PROCESS_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Contextual);

const PROCESS_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("stage", "Observed configuration or connection stage.").required(),
    FieldDescriptor::code("reason", "Reviewed outcome or failure category.").required(),
    FieldDescriptor::code("outcome", "Observed local result.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Meaning and investigation hints without paths, credentials, or provider output.",
    )
    .required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Measured elapsed operation time when available.",
    ),
    FieldDescriptor::count(
        "exit_code",
        "Observed nonnegative process exit code when available.",
    ),
    FieldDescriptor::count(
        "exit_signal",
        "Observed Unix termination signal when available.",
    ),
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
