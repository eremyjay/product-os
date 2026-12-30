//! Stable structured event descriptors emitted at OAuth/OIDC HTTP boundaries.

use product_os_log_trace::{EventCode, EventDescriptor, FieldDescriptor};

const OIDC_OPERATIONS: &[&str] = &[
    "discovery",
    "jwks",
    "authorize",
    "dynamic_registration",
    "token",
    "token_json",
    "device_code",
    "decision",
    "revoke",
    "introspect",
];

const OIDC_REASONS: &[&str] = &[
    "response_prepared",
    "http_client_error",
    "http_server_error",
    "authorization_denied",
    "audit_record_failed",
    "invalid_client",
    "invalid_grant",
    "unauthorized_client",
    "access_denied",
    "invalid_target",
    "server_error",
    "oauth_endpoint_error",
    "response_header_error",
    "encoding_error",
    "form_error",
    "query_error",
    "body_error",
    "authorization_error",
    "oauth_protocol_error",
    "internal_error",
    "temporarily_unavailable",
    "invalid_client_metadata",
    "invalid_redirect_uri",
    "unsupported_grant_type",
    "unsupported_response_type",
    "invalid_request",
    "invalid_scope",
    "invalid_token",
    "storage_unavailable",
    "invalid_metadata_shape",
    "missing_redirect_uris",
    "too_many_redirect_uris",
    "duplicate_redirect_uris",
    "redirect_uri_not_allowlisted",
    "unsupported_response_types",
    "unsupported_token_endpoint_auth_method",
    "public_client_must_not_send_client_secret",
    "unsupported_or_duplicate_grant_types",
    "public_refresh_token_rotation_not_supported",
    "invalid_client_name",
    "invalid_client_uri",
    "invalid_scope_policy",
    "invalid_requested_scope",
    "requested_scope_not_allowed",
    "application_registration_store_failed",
    "client_registration_store_failed",
    "application_registration_conflict",
    "client_registration_conflict",
    "client_secret_preparation_failed",
    "unsupported_application_type",
    "invalid_registration_endpoint",
    "dcr_not_enabled",
];

pub(crate) const AUDIT_OPERATIONS: &[&str] = &[
    "authorize",
    "dynamic_registration",
    "token",
    "token_json",
    "device_code",
    "decision",
    "revoke",
    "introspect",
    "introspect_product_os",
    "authenticate",
    "oauth_consent_decision",
    "relay_bootstrap",
    "relay_direct_identity",
    "oauth_test_login",
    "oauth_test_consent",
    "browser_pairing_api",
    "browser_control_api",
    "other",
];

static AUDIT_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "operation",
        AUDIT_OPERATIONS,
        "Bounded decision boundary category; unknown host categories become other.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "decision_outcome",
        &["allowed", "denied", "error"],
        "Security decision being recorded, without actor or credential data.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "reason",
        &[
            "audit_acknowledged",
            "audit_not_acknowledged",
            "audit_interrupted",
            "audit_panicked",
            "auditor_unconfigured",
        ],
        "Observed audit writer boundary.",
    )
    .required(),
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed audit outcome and recovery guidance.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed time awaiting the audit boundary.")
        .required(),
];

/// The configured audit writer acknowledged the decision.
pub static AUDIT_ACKNOWLEDGED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.audit.acknowledged"),
    "Security audit writer acknowledged a decision.",
    "After the configured writer returns Ok; durability depends on the host writer.",
    AUDIT_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// The audit writer returned an error.
pub static AUDIT_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.audit.failed"),
    "Security audit writer did not acknowledge a decision.",
    "After the configured writer returns an error; partial writes may exist.",
    AUDIT_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// The audit writer future was dropped before returning.
pub static AUDIT_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.audit.interrupted"),
    "Security audit observation was interrupted.",
    "When the pending audit future is dropped before an acknowledged result.",
    AUDIT_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// Audit observation ended while the stack was unwinding.
pub static AUDIT_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.audit.panicked"), "Security audit observation unwound.",
    "When the audit observation is dropped during unwinding before a result; the writer or its caller may have panicked.", AUDIT_FIELDS,
).with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// The host did not configure an audit writer.
pub static AUDIT_UNCONFIGURED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.audit.unconfigured"),
    "No security audit writer is configured.",
    "When the optional host audit writer is absent and no write was attempted.",
    AUDIT_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Observed);

static ENDPOINT_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code_with_values(
        "operation",
        OIDC_OPERATIONS,
        "OAuth/OIDC endpoint category.",
    )
    .required(),
    FieldDescriptor::status_code(
        "status",
        "Constructed HTTP response status, not proof of delivery.",
    )
    .required(),
    FieldDescriptor::code_with_values(
        "reason",
        OIDC_REASONS,
        "Reviewed endpoint outcome category.",
    )
    .required(),
    FieldDescriptor::explanation(
        "explanation",
        "Outcome meaning, limits and investigation guidance.",
    )
    .required(),
    FieldDescriptor::code("stage", "Observed response construction or audit boundary.").required(),
    FieldDescriptor::code(
        "outcome",
        "Response prepared, request rejected or processing failed.",
    )
    .required(),
    FieldDescriptor::status_code(
        "original_status",
        "Prepared response status before an audit failure replaced it.",
    ),
    FieldDescriptor::code(
        "original_reason",
        "Safe reason before an audit failure replaced the response.",
    ),
];

static CIMD_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::duration_ms("duration_ms", "Elapsed metadata resolution time.").required(),
    FieldDescriptor::code("reason", "Reviewed resolution outcome category.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Resolution meaning and investigation guidance.",
    )
    .required(),
    FieldDescriptor::code("stage", "Last observed resolver stage.").required(),
    FieldDescriptor::code(
        "outcome",
        "Resolved, degraded, rejected, failed or unconfirmed outcome.",
    )
    .required(),
    FieldDescriptor::code("cache_state", "Observed cache lookup state.").required(),
    FieldDescriptor::code(
        "cache_write",
        "Whether the result was cached, skipped or unavailable.",
    )
    .required(),
    FieldDescriptor::code(
        "cause_reason",
        "Safe retrieval or validation cause, including behind stale-cache fallback.",
    ),
    FieldDescriptor::duration_ms(
        "timeout_ms",
        "Configured deadline when observation ends during admission or fetch.",
    ),
    FieldDescriptor::count("document_bytes", "Fetched document size before validation."),
    FieldDescriptor::duration_ms(
        "max_age_ms",
        "Bounded cache lifetime for newly validated metadata.",
    ),
];

static ACCESS_TOKEN_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("reason", "Safe token-validation branch category.").required(),
    FieldDescriptor::explanation(
        "explanation",
        "Meaning and guidance without credential data.",
    )
    .required(),
    FieldDescriptor::code("stage", "Last observed token-validation stage.").required(),
    FieldDescriptor::code(
        "outcome",
        "Authenticated, rejected, failed or unconfirmed outcome.",
    )
    .required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed validation time.").required(),
    FieldDescriptor::code(
        "cause_reason",
        "Typed underlying storage cause when retained.",
    ),
    FieldDescriptor::explanation("cause_explanation", "Reviewed storage cause guidance."),
];

static TOKEN_LIFECYCLE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Issuer token lifecycle operation.").required(),
    FieldDescriptor::code("stage", "Last observed issuer operation stage.").required(),
    FieldDescriptor::code("reason", "Stable outcome category.").required(),
    FieldDescriptor::explanation("explanation", "Reviewed cause and outcome guidance.").required(),
    FieldDescriptor::code("outcome", "Observed lifecycle outcome.").required(),
    FieldDescriptor::duration_ms("duration_ms", "Elapsed operation time.").required(),
    FieldDescriptor::count(
        "rows_affected",
        "Rows confirmed by the primary write, when known.",
    ),
    FieldDescriptor::code("cause_reason", "Typed storage cause, when available."),
    FieldDescriptor::explanation("cause_explanation", "Reviewed storage cause guidance."),
];

/// An issuer token lifecycle operation returned successfully.
pub static TOKEN_LIFECYCLE_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.token_lifecycle.completed"),
    "OAuth token lifecycle operation completed.",
    "After a refresh or revocation operation returned successfully; deletion can match no rows.",
    TOKEN_LIFECYCLE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// An issuer token lifecycle operation rejected an invalid grant or client.
pub static TOKEN_LIFECYCLE_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.token_lifecycle.rejected"),
    "OAuth token lifecycle input rejected.",
    "After an observed grant or client validation rejection.",
    TOKEN_LIFECYCLE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);
/// An issuer token lifecycle operation failed in its infrastructure.
pub static TOKEN_LIFECYCLE_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.token_lifecycle.failed"),
    "OAuth token lifecycle operation failed.",
    "When signing, storage, or transaction preparation fails.",
    TOKEN_LIFECYCLE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);
/// A polled issuer token lifecycle operation ended before returning.
pub static TOKEN_LIFECYCLE_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.token_lifecycle.interrupted"),
    "OAuth token lifecycle outcome unconfirmed.",
    "When a polled operation is dropped before a result; writes may have committed.",
    TOKEN_LIFECYCLE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// An issuer token lifecycle operation unwound.
pub static TOKEN_LIFECYCLE_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.token_lifecycle.panicked"),
    "OAuth token lifecycle operation unwound.",
    "During panic unwinding; write outcomes may be unconfirmed.",
    TOKEN_LIFECYCLE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// An OAuth/OIDC HTTP endpoint returned a response.
pub static ENDPOINT_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.endpoint.completed"),
    "An OAuth/OIDC endpoint completed processing a request.",
    "After an endpoint has constructed its HTTP response.",
    ENDPOINT_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// An OAuth/OIDC endpoint rejected a request.
pub static ENDPOINT_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.endpoint.rejected"),
    "An OAuth/OIDC endpoint rejected a request.",
    "After an endpoint has constructed its client error response; request payloads and credentials are not included.",
    ENDPOINT_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// An OAuth/OIDC endpoint encountered an internal or availability failure.
pub static ENDPOINT_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.endpoint.failed"),
    "An OAuth/OIDC endpoint encountered an internal or availability failure.",
    "After an endpoint has constructed its server error response; request payloads and credentials are not included.",
    ENDPOINT_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// CIMD metadata resolution succeeded.
pub static CIMD_RESOLVED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.cimd.resolved"),
    "CIMD client metadata was validated and resolved.",
    "After metadata resolution returns successfully; client identifiers and document contents are excluded.",
    CIMD_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Succeeded);

/// CIMD metadata resolution failed or rejected the supplied identifier/document.
pub static CIMD_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.cimd.failed"),
    "CIMD client metadata could not be resolved.",
    "After metadata resolution returns a typed error; client identifiers and document contents are excluded.",
    CIMD_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// An access token passed authority validation.
pub static ACCESS_TOKEN_AUTHENTICATED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.access_token.authenticated"),
    "An OAuth access token was accepted by the authority.",
    "After its stored grant, expiry, and client registration have been checked; token material is excluded.",
    ACCESS_TOKEN_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Succeeded);

/// An access token was rejected by the authority.
pub static ACCESS_TOKEN_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.access_token.rejected"),
    "An OAuth access token was rejected by the authority.",
    "After token lookup or expiry validation rejects the credential; token material is excluded.",
    ACCESS_TOKEN_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// Authority storage failed while validating an access token.
pub static ACCESS_TOKEN_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.access_token.failed"),
    "OAuth access-token validation could not complete.",
    "After token or client lookup fails due to storage availability; token material and raw errors are excluded.",
    ACCESS_TOKEN_FIELDS,
)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Complete producer descriptor manifest for consumer policy coverage.
pub const ALL: &[&EventDescriptor] = &[
    &TOKEN_LIFECYCLE_COMPLETED,
    &TOKEN_LIFECYCLE_REJECTED,
    &TOKEN_LIFECYCLE_FAILED,
    &TOKEN_LIFECYCLE_INTERRUPTED,
    &TOKEN_LIFECYCLE_PANICKED,
    &AUDIT_ACKNOWLEDGED,
    &AUDIT_FAILED,
    &AUDIT_INTERRUPTED,
    &AUDIT_PANICKED,
    &AUDIT_UNCONFIGURED,
    &ENDPOINT_COMPLETED,
    &ENDPOINT_REJECTED,
    &ENDPOINT_FAILED,
    &CIMD_RESOLVED,
    &CIMD_FAILED,
    &CIMD_DEGRADED,
    &CIMD_UNAVAILABLE,
    &CIMD_INTERRUPTED,
    &CIMD_PANICKED,
    &ACCESS_TOKEN_AUTHENTICATED,
    &ACCESS_TOKEN_REJECTED,
    &ACCESS_TOKEN_FAILED,
    &ACCESS_TOKEN_INTERRUPTED,
    &ACCESS_TOKEN_PANICKED,
];

/// Resolution used stale metadata or could not use its local cache.
pub static CIMD_DEGRADED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.cimd.degraded"), "CIMD resolution returned with degraded caching",
    "When recent stale metadata is used after temporary fetch failure or cache access was unavailable.", CIMD_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);
/// Fetch infrastructure or capacity prevented resolution.
pub static CIMD_UNAVAILABLE: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.cimd.unavailable"), "CIMD resolution unavailable",
    "On fetch setup/availability failures, admission timeout, or closed fetch slots without successful fallback.", CIMD_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Degraded);
/// A polled metadata resolution was dropped before returning.
pub static CIMD_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.cimd.interrupted"),
    "CIMD resolution outcome unconfirmed",
    "On dropped resolution futures; no client authorization outcome or cache rollback is inferred.",
    CIMD_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// Resolution unwound before returning.
pub static CIMD_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.cimd.panicked"), "CIMD resolution unwound",
    "During panic unwinding, without panic payloads; aborts and process termination cannot be observed.", CIMD_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// Token validation was dropped before returning a result.
pub static ACCESS_TOKEN_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.access_token.interrupted"), "OAuth token validation outcome unconfirmed",
    "When a polled authority validation future is dropped; no authentication or revocation outcome is inferred.", ACCESS_TOKEN_FIELDS)
    .with_outcome(::product_os_log_trace::EventOutcome::Interrupted);
/// Token validation unwound before returning a result.
pub static ACCESS_TOKEN_PANICKED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.oauth.access_token.panicked"),
    "OAuth token validation unwound",
    "During unwinding without panic payloads; process abort/termination cannot be observed.",
    ACCESS_TOKEN_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

#[cfg(test)]
mod observability_policy_contract {
    use super::*;
    use product_os_log_trace::tracing::{
        product_os_server_default_policy, validate_policy_coverage,
    };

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
