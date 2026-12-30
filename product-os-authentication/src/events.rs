//! Stable operational event points published by the authentication crate.

use product_os_log_trace::{
    Event, EventCode, EventDescriptor, EventField, Explanation, FieldDescriptor, FieldValue,
    LogTrace,
};

const OPERATION_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed operational detail and cause hints.",
    )
    .required(),
    FieldDescriptor::code("operation", "Authentication operation category."),
    FieldDescriptor::code("outcome", "Allowlisted operation outcome category."),
    FieldDescriptor::code("reason", "Reason for the reported result.").required(),
];
const FAILURE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed operational detail and cause hints.",
    )
    .required(),
    FieldDescriptor::code("operation", "Authentication operation category."),
    FieldDescriptor::code("reason", "Allowlisted internal failure category.").required(),
    FieldDescriptor::code("stage", "Dependency operation stage when known."),
    FieldDescriptor::status_code("status", "Issuer HTTP status when available."),
    FieldDescriptor::code("cause_reason", "Typed dependency failure category."),
    FieldDescriptor::explanation("cause_explanation", "Reviewed dependency detail."),
];
const WARNING_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::explanation(
        "explanation",
        "Reviewed operational detail and cause hints.",
    )
    .required(),
    FieldDescriptor::code("operation", "Authentication configuration operation."),
    FieldDescriptor::code("reason", "Allowlisted configuration warning category.").required(),
];

/// A user-account operation completed. Does not contain identity data.
pub const OPERATION_COMPLETED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.authentication.operation.completed"),
    "Authentication operation completed",
    "Emitted after a supported authentication operation reaches success.",
    OPERATION_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

/// A user-account or provider operation failed with a safe category.
pub const OPERATION_FAILED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.authentication.operation.failed"),
    "Authentication operation failed",
    "Emitted when an internal authentication operation fails.",
    FAILURE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Failed);

/// A request was rejected by an authentication policy or credential check.
pub const OPERATION_REJECTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.authentication.operation.rejected"),
    "Authentication operation rejected",
    "Expected authentication rejection, distinct from dependency failure.",
    WARNING_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Rejected);

/// Emits a reviewed rejection without identity or credential values.
pub fn emit_rejected(trace: &LogTrace, operation: &'static str, reason: &'static str) {
    let fields = [
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("reason", FieldValue::Code(reason)),
        detail(reason),
    ];
    let _ = trace.emit(&Event::new(&OPERATION_REJECTED, &fields));
}

/// Authentication provider configuration needs attention.
pub const CONFIGURATION_WARNING: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.authentication.configuration.warning"),
    "Authentication provider configuration warning",
    "Emitted when provider configuration cannot be used and the service falls back safely.",
    WARNING_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Degraded);

/// Emits a categorized success event.
pub fn emit_completed(log_trace: &LogTrace, operation: &'static str, outcome: &'static str) {
    let _ = log_trace.emit(&Event::new(
        &OPERATION_COMPLETED,
        &[
            EventField::new("operation", FieldValue::Code(operation)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new("reason", FieldValue::Code(outcome)),
            detail(outcome),
        ],
    ));
}

/// Emits a categorized failure event.
pub fn emit_failed(log_trace: &LogTrace, operation: &'static str, reason: &'static str) {
    let _ = log_trace.emit(&Event::new(
        &OPERATION_FAILED,
        &[
            EventField::new("operation", FieldValue::Code(operation)),
            EventField::new("reason", FieldValue::Code(reason)),
            detail(reason),
        ],
    ));
}

/// Emits a categorized configuration warning.
pub fn emit_warning(log_trace: &LogTrace, operation: &'static str, reason: &'static str) {
    let _ = log_trace.emit(&Event::new(
        &CONFIGURATION_WARNING,
        &[
            EventField::new("operation", FieldValue::Code(operation)),
            EventField::new("reason", FieldValue::Code(reason)),
            detail(reason),
        ],
    ));
}

/// A store write returned; row counts do not imply delivery or remote revocation.
pub const WRITE_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.authentication.write.returned"),
    "Authentication write returned",
    "A local account/session write completed with a reported affected-row count.",
    &[
        FieldDescriptor::code("operation", "Account/session write category.").required(),
        FieldDescriptor::code("reason", "Whether any rows were reported affected.").required(),
        FieldDescriptor::explanation("explanation", "Reviewed write result limitations.")
            .required(),
        FieldDescriptor::count(
            "rows_affected",
            "Backend reported affected rows, not a count of identities delivered to.",
        )
        .required(),
        FieldDescriptor::duration_ms(
            "duration_ms",
            "Elapsed time since this local operation began.",
        )
        .required(),
    ],
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);

pub(crate) fn emit_write_returned(
    trace: &LogTrace,
    operation: &'static str,
    rows: u64,
    started: std::time::Instant,
) {
    let reason = if rows == 0 {
        "write_zero_rows"
    } else {
        "write_rows_reported"
    };
    let fields = [
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("reason", FieldValue::Code(reason)),
        detail(reason),
        EventField::new("rows_affected", FieldValue::Count(rows)),
        EventField::new(
            "duration_ms",
            FieldValue::DurationMs(started.elapsed().as_millis().min(u64::MAX as u128) as u64),
        ),
    ];
    let _ = trace.emit(&Event::new(&WRITE_RETURNED, &fields));
}

const LIFECYCLE_FIELDS: &[FieldDescriptor] = &[
    FieldDescriptor::code("operation", "Local authentication operation category.").required(),
    FieldDescriptor::code("reason", "Observed return or interruption category.").required(),
    FieldDescriptor::explanation("explanation", "Limits of the observed local outcome.").required(),
    FieldDescriptor::duration_ms(
        "duration_ms",
        "Elapsed time from first poll to return or drop.",
    )
    .required(),
];

/// A local operation returned, including rejected/error results.
pub const OPERATION_RETURNED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.authentication.operation.returned"),
    "Authentication operation returned",
    "Timing summary; detailed success, rejection and failure events remain separate.",
    LIFECYCLE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Completed);
/// A polled operation was dropped before its return could be observed.
pub const OPERATION_INTERRUPTED: EventDescriptor = EventDescriptor::new(
    EventCode::new("product_os.authentication.operation.interrupted"),
    "Authentication operation interrupted",
    "Observed future drop, not proof of cancellation or rollback of external work.",
    LIFECYCLE_FIELDS,
)
.with_outcome(::product_os_log_trace::EventOutcome::Interrupted);

struct OperationGuard<'a> {
    trace: &'a LogTrace,
    operation: &'static str,
    started: std::time::Instant,
    returned: bool,
    interrupted_reason: &'static str,
}
impl OperationGuard<'_> {
    fn emit(&self, descriptor: &'static EventDescriptor, reason: &'static str) {
        let fields = [
            EventField::new("operation", FieldValue::Code(self.operation)),
            EventField::new("reason", FieldValue::Code(reason)),
            detail(reason),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ];
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}
impl Drop for OperationGuard<'_> {
    fn drop(&mut self) {
        if !self.returned {
            // A consumer hook must not cause a second panic during unwinding.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.emit(&OPERATION_INTERRUPTED, self.interrupted_reason);
            }));
        }
    }
}

pub(crate) async fn observe<T, E>(
    trace: &LogTrace,
    operation: &'static str,
    future: impl core::future::Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let mut guard = OperationGuard {
        trace,
        operation,
        started: std::time::Instant::now(),
        returned: false,
        interrupted_reason: "operation_unconfirmed",
    };
    let result = future.await;
    guard.returned = true;
    guard.emit(
        &OPERATION_RETURNED,
        if result.is_ok() {
            "returned_ok"
        } else {
            "returned_error"
        },
    );
    result
}

/// Observe a synchronous operation with the same return and unwind contract.
#[cfg(feature = "passkeys")]
pub(crate) fn observe_sync<T, E>(
    trace: &LogTrace,
    operation: &'static str,
    run: impl FnOnce() -> Result<T, E>,
) -> Result<T, E> {
    let mut guard = OperationGuard {
        trace,
        operation,
        started: std::time::Instant::now(),
        returned: false,
        interrupted_reason: "operation_unconfirmed",
    };
    let result = run();
    guard.returned = true;
    guard.emit(
        &OPERATION_RETURNED,
        if result.is_ok() {
            "returned_ok"
        } else {
            "returned_error"
        },
    );
    result
}

/// Observe a remote revocation wait after the local logout write returned.
#[cfg(any(feature = "issue_token", test))]
pub(crate) async fn observe_remote_revocation<T>(
    trace: &LogTrace,
    future: impl core::future::Future<Output = T>,
) -> T {
    let mut guard = OperationGuard {
        trace,
        operation: "logout_remote",
        started: std::time::Instant::now(),
        returned: false,
        interrupted_reason: "remote_revocation_unconfirmed",
    };
    let result = future.await;
    guard.returned = true;
    result
}

/// Complete producer descriptor manifest for consumer policy coverage.
pub const ALL: &[&EventDescriptor] = &[
    &OPERATION_COMPLETED,
    &OPERATION_FAILED,
    &OPERATION_REJECTED,
    &CONFIGURATION_WARNING,
    &WRITE_RETURNED,
    &OPERATION_RETURNED,
    &OPERATION_INTERRUPTED,
];

fn detail(reason: &str) -> EventField<'static> {
    let text = match reason {
        "passkey_invalid" => "The passkey operation rejected the supplied credential or ceremony. Identity, credential and challenge data are excluded.",
        "passkey_storage" => "The passkey storage operation failed. Check the local credential database and shared limiter; earlier writes may have returned.",
        "passkey_rate_limited" => "The passkey attempt limit was reached. Wait for the configured window before retrying.",
        "passkey_configuration" => "The passkey configuration was rejected. Check the relying-party ID, allowed origins and configured limits.",
        "passkey_unavailable" => "The passkey service was unavailable. Check its configured dependencies before retrying.",
        "rate_limited" => "The shared attempt limiter denied this attempt. Wait for the configured window before retrying; no credential check was performed by this operation.",
        "email_not_allowed" => "The configured email allowlist denied this request. Check the configured admission policy; the identity is intentionally omitted.",
        "account_missing" => "The account lookup completed without a matching account. The public response remains generic to avoid revealing account existence.",
        "account_locked" => "The account is locked and activation was not applied. Review the account policy through an authorized administrative path.",
        "login_state_denied" => "The account state does not permit login; the account may require activation or be locked. No password was checked.",
        "activation_code_rejected" => "Activation code verification failed. This legacy category does not distinguish expiry, mismatch or invalid stored payload; newer service events provide a specific code reason.",
        "password_rejected" => "Password verification did not accept the credential. The password may be incorrect or this account may lack a password login method; the verifier does not distinguish these causes here.",
        "activation_updated" => "The activation update returned successfully. This event does not establish affected-row count or session issuance.",
        "already_activated" => "The account was already provisioned or active. No activation write was needed and no session was issued by this operation.",
        "credential_verified" => "The account permits login and its password check succeeded. This event does not confirm session issuance or delivery to the caller.",
        "email_empty" => "The normalized email was empty. Supply an admitted address before requesting a code.",
        "account_creation_disabled" => "No account matched and automatic account creation is disabled for this code flow. No code was stored.",
        "code_account_locked" => "The account state blocks this code flow. No successful code authentication is confirmed.",
        "code_protection_failed" => "Protecting or serializing the generated code failed before its update. A newly created account may already exist; inspect security/configuration health before retrying.",
        "code_missing" => "No stored code was available for this provider. It may not have been requested or may already have been consumed; request a new code if needed.",
        "code_payload_invalid" => "The stored code payload could not be decoded. Check persisted data compatibility; no authentication success is confirmed.",
        "code_expired" => "The stored code expiry preceded verification time. Request a new code; check clock alignment if expiry is unexpected.",
        "code_mismatch" => "The supplied code did not verify against the stored hash. Check the latest issued code; hash verification does not expose a more precise cause.",
        "code_stored" => "The code storage update returned successfully. Affected-row count and message delivery are not confirmed by this event.",
        "code_stored_new_account" => "Account creation and the code storage update returned successfully. Delivery and session issuance remain separate operations.",
        "code_consumption_update_returned" => "Code verification succeeded and the consumption/account-state update returned successfully. This does not establish affected-row count, concurrent replay exclusion or session issuance.",
        "provider_accepted" => "The configured outbound provider returned success. Recipient delivery and reading of the email are not confirmed.",
        "delivery_not_configured" => "No outbound provider is configured. The generated code is returned to the caller, which must arrange delivery.",
        "delivery_feature_disabled" => "Built-in outbound messaging is disabled in this build. The generated code is returned to the caller, which must arrange delivery.",
        "write_zero_rows" => "The backend returned success but reported zero affected rows. The target may be absent or unchanged; this does not confirm the requested account/session change.",
        "write_rows_reported" => "The backend returned success and reported affected rows. This confirms only the local write result, not remote token revocation, message delivery or concurrent-session exclusion.",
        "status_serialization_failed" => "Account status serialization failed before the write. Check status representation compatibility; no status write was attempted.",
        "session_missing" => "The supplied token digest did not match a local session. No session removal was written by this branch.",
        "revocation_lock_timeout" => "The issuer controller lock was unavailable within the configured wait. Local logout has already returned from its write; remote token revocation is unconfirmed.",
        "revocation_prepare_failed" => "The issuer revocation request could not be prepared. Check feature registration and routing; the local logout write already returned.",
        "revocation_request_failed" => "The issuer revocation request failed. The local logout write already returned; remote revocation may or may not have occurred.",
        "revocation_response_rejected" => "The issuer did not return the required success status, or its status could not be read. Local logout already returned from its write; remote revocation is unconfirmed.",
        "issuer_controller_unavailable" => "The issuer controller is not configured. The requested token operation could not be sent.",
        "issuer_lock_timeout" => "The issuer controller lock was unavailable within the configured wait. The token request was not prepared.",
        "issuer_prepare_failed" => "The issuer request could not be prepared. Check feature registration and routing; the request was not sent by this operation.",
        "issuer_request_failed" => "The issuer request did not return a usable response. The issuer may have received the request; inspect the typed cause before retrying.",
        "issuer_response_invalid" => "The issuer response could not be decoded or lacked required data. Token processing did not complete; an issuance request may already have minted a token.",
        "issuer_session_conflict" => "The issuer returned a token but the local session write did not report one affected row. The token may exist at the issuer without a stored local session.",
        "token_expiry_missing" => "The introspection response lacked a usable expiration. The token was rejected.",
        "token_expired" => "The introspection expiration was not later than the current time. The token was rejected.",
        "token_scope_missing" => "The introspection response lacked a scope string. The token was rejected.",
        "token_inactive" => "The introspection response did not mark the token active. The token was rejected.",
        "token_client_mismatch" => "The introspection client identifier did not match the configured client. The token was rejected.",
        "token_subject_mismatch" => "The introspection subject did not match the configured client. The token was rejected.",
        "token_issuer_mismatch" => "The introspection issuer did not match the configured issuer. The token was rejected.",
        "token_audience_mismatch" => "The introspection audience did not contain the configured audience. The token was rejected.",
        "token_scope_denied" => "The granted scopes did not contain every required scope. The token was rejected.",
        "token_issue_stored" => "The issuer returned an access token and the local session write reported one affected row. Delivery to the caller is not confirmed.",
        "token_verified" => "The introspection checks and requested scopes passed and one eligible local session matched. No credential or account data is included.",
        "session_not_unique" => "More than one eligible local account matched the token digest. Token verification was rejected; inspect local session integrity.",
        "token_session_missing" => "The supplied token digest did not match an eligible local session. Token verification was rejected.",
        "remote_revocation_accepted" => "The issuer returned the expected success status after the local logout write. This is an issuer acknowledgment, not proof that every consumer has rejected the token.",
        "remote_revocation_not_requested" => "Local logout returned from its write, but remote revocation was not requested because no token or issuer controller was available. Account-wide logout clears local digests only.",
        "remote_revocation_feature_disabled" => "Local logout returned from its write. This build does not request remote issuer revocation.",
        "returned_ok" => "The local operation returned Ok. This timing record does not interpret its value, confirm delivery, affected rows or session issuance; inspect the detailed outcome event.",
        "returned_error" => "The local operation returned an error. Inspect its detailed rejection or failure event; prior writes or message submission may already have occurred.",
        "remote_revocation_unconfirmed" => "The local logout write returned before the issuer revocation wait was interrupted. The issuer may have received or applied the request. Check issuer state before retrying; local logout is not rolled back.",
        "operation_unconfirmed" => "The polled operation was dropped before a return was observed. This may follow cancellation or unwinding; storage, issuer or delivery work may already have taken effect. No rollback or remote cancellation is confirmed.",
        "activation_protection_failed" => "Protecting or serializing the activation code failed before account insertion. Check security/configuration health; no account insert was attempted by this branch.",
        "password_protection_failed" => "Protecting the account password failed before insertion. Check security/configuration health; no account insert was attempted by this branch.",
        "schema_setup_returned" => "Account and rate-limit schema setup and the legacy-session scan returned successfully. Any required cleanup writes returned; existing tables may have been reused, and this is not proof of remote token revocation.",
        "created" => "The account insert returned successfully. Activation and message delivery have not been confirmed by this event.",
        "storage_error" => "The authentication storage operation failed. Inspect the typed cause and database availability; this event does not establish whether an earlier write persisted.",
        "provider_error" => "The outbound provider did not confirm email-code delivery. Check provider configuration and availability; an error does not prove that no message was sent.",
        _ => "The authentication operation reported this category without more specific detail. Inspect the operation and caller configuration; no recovery is confirmed.",
    };
    EventField::new(
        "explanation",
        FieldValue::Explanation(Explanation::from_reviewed(text).expect("reviewed explanation")),
    )
}

/// Retains a typed storage cause without logging database messages or identities.
pub fn emit_store_failed(
    trace: &LogTrace,
    operation: &'static str,
    error: &product_os_store::ProductOSStoreError,
) {
    emit_store_failed_at(trace, operation, "storage", error);
}

/// Emits a typed storage failure at a known operation stage.
pub fn emit_store_failed_at(
    trace: &LogTrace,
    operation: &'static str,
    stage: &'static str,
    error: &product_os_store::ProductOSStoreError,
) {
    let (reason, explanation) = error.diagnostic_detail();
    let fields = [
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("reason", FieldValue::Code("storage_error")),
        if operation == "token_issue" && stage == "session_update" {
            EventField::new("explanation", FieldValue::Explanation(Explanation::from_reviewed(
                "The issuer returned a token but the local session write failed. The token may exist at the issuer without a stored local session."
            ).expect("reviewed issuer explanation")))
        } else {
            detail("storage_error")
        },
        EventField::new("stage", FieldValue::Code(stage)),
        EventField::new("cause_reason", FieldValue::Code(reason)),
        EventField::new(
            "cause_explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed storage explanation"),
            ),
        ),
    ];
    let _ = trace.emit(&Event::new(&OPERATION_FAILED, &fields));
}

/// Report an issuer failure without copying request, response or credential data.
#[cfg(feature = "issue_token")]
#[allow(deprecated)]
pub(crate) fn emit_issuer_failed(
    trace: &LogTrace,
    operation: &'static str,
    reason: &'static str,
    stage: &'static str,
    error: Option<&product_os_request::ProductOSRequestError>,
    status: Option<u16>,
) {
    use product_os_request::ProductOSRequestError as E;
    let mut fields = vec![
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("reason", FieldValue::Code(reason)),
        detail(reason),
        EventField::new("stage", FieldValue::Code(stage)),
    ];
    if let Some(error) = error {
        let (cause, explanation) = match error {
            E::InvalidUri(_) => ("request_uri_invalid", "The issuer request URI was rejected by the client. Check endpoint configuration."),
            E::Timeout(_) => ("request_timeout", "The issuer request timed out. The peer may have received it."),
            E::Tls(_) => ("request_tls_failed", "The issuer TLS connection failed. Check the configured trust policy and peer health."),
            E::BodyError(_) => ("response_body_failed", "The issuer response body could not be read or decoded."),
            _ => ("request_error", "The issuer client returned an error without a more specific public category."),
        };
        fields.push(EventField::new("cause_reason", FieldValue::Code(cause)));
        fields.push(EventField::new(
            "cause_explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(explanation).expect("reviewed issuer explanation"),
            ),
        ));
    }
    if let Some(status) = status {
        fields.push(EventField::new("status", FieldValue::StatusCode(status)));
    }
    let _ = trace.emit(&Event::new(&OPERATION_FAILED, &fields));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    #[derive(Default)]
    struct Capture(Mutex<Vec<String>>);
    impl product_os_log_trace::EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), product_os_log_trace::EmitError> {
            event.validate().unwrap();
            for omitted in event.fields {
                let fields: Vec<_> = event
                    .fields
                    .iter()
                    .filter(|f| f.key != omitted.key)
                    .copied()
                    .collect();
                assert_eq!(
                    Event::new(event.descriptor, &fields).validate().is_err(),
                    event
                        .descriptor
                        .fields
                        .iter()
                        .any(|f| f.key == omitted.key && f.required)
                );
            }
            let mut rows = self.0.lock().unwrap();
            rows.push(event.descriptor.code.as_str().into());
            for field in event.fields {
                rows.push(match field.value {
                    FieldValue::Code(v) => v.into(),
                    FieldValue::Explanation(v) => v.as_str().into(),
                    FieldValue::Count(v) | FieldValue::DurationMs(v) => v.to_string(),
                    _ => panic!("unexpected field"),
                });
            }
            Ok(())
        }
    }
    #[test]
    fn diagnostic_operation_returns_and_dropped_futures_are_distinct() {
        use core::future::Future;
        use core::task::{Context, Poll};
        struct NoopWake;
        impl std::task::Wake for NoopWake {
            fn wake(self: std::sync::Arc<Self>) {}
        }
        let waker = std::task::Waker::from(std::sync::Arc::new(NoopWake));
        let mut context = Context::from_waker(&waker);
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        {
            let mut future = Box::pin(observe(
                &trace,
                "false_result",
                std::future::ready(Ok::<_, ()>(false)),
            ));
            assert_eq!(future.as_mut().poll(&mut context), Poll::Ready(Ok(false)));
        }
        {
            let mut future = Box::pin(observe(
                &trace,
                "error_result",
                std::future::ready(Err::<(), _>("PRIVATE_ERROR")),
            ));
            assert_eq!(
                future.as_mut().poll(&mut context),
                Poll::Ready(Err("PRIVATE_ERROR"))
            );
        }
        {
            let mut future = Box::pin(observe(
                &trace,
                "pending",
                std::future::pending::<Result<(), ()>>(),
            ));
            assert_eq!(future.as_mut().poll(&mut context), Poll::Pending);
        }
        // Never-polled async work never started and must not report an interruption.
        drop(observe(
            &trace,
            "never_polled",
            std::future::pending::<Result<(), ()>>(),
        ));
        let rows = capture.0.lock().unwrap();
        for reason in ["returned_ok", "returned_error", "operation_unconfirmed"] {
            assert_eq!(rows.iter().filter(|v| v.as_str() == reason).count(), 1);
        }
        assert!(!rows.iter().any(|v| v == "never_polled"));
        assert!(!rows.join(" ").contains("PRIVATE_ERROR"));
    }

    #[test]
    fn remote_revocation_drop_reports_prior_local_write() {
        use core::future::Future;
        use core::task::{Context, Poll};
        struct NoopWake;
        impl std::task::Wake for NoopWake {
            fn wake(self: std::sync::Arc<Self>) {}
        }
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        let waker = std::task::Waker::from(std::sync::Arc::new(NoopWake));
        let mut context = Context::from_waker(&waker);
        {
            let mut wait = Box::pin(observe_remote_revocation(
                &trace,
                std::future::pending::<()>(),
            ));
            assert_eq!(wait.as_mut().poll(&mut context), Poll::Pending);
        }
        let rows = capture.0.lock().unwrap();
        assert_eq!(
            rows.iter()
                .filter(|value| *value == "remote_revocation_unconfirmed")
                .count(),
            1
        );
        assert!(rows
            .iter()
            .any(|value| value.contains("local logout write returned")));
        assert!(!rows.iter().any(|value| value == "PRIVATE_TOKEN"));
    }

    #[tokio::test]
    async fn diagnostic_account_writes_report_zero_rows_without_claiming_change() {
        let config = product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sink,
            host: "PRIVATE_HOST".into(),
            port: 5432,
            secure: false,
            db_name: "PRIVATE_DB".into(),
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
            connection_url: None,
        };
        let capture = Box::leak(Box::new(Capture::default()));
        let service = crate::ProductOSAuthentication::new_with_log_trace(
            &crate::Authentication::default(),
            std::sync::Arc::new(
                product_os_store::ProductOSRelationalStore::try_new(&config).unwrap(),
            ),
            #[cfg(any(feature = "issue_token", feature = "authentication_layer"))]
            None,
            #[cfg(feature = "issue_token")]
            String::new(),
            LogTrace::from_static(capture),
        );
        let id = uuid::Uuid::nil();
        assert!(service.block(id).await.unwrap());
        assert!(service.unblock(id).await.unwrap());
        assert!(service
            .update_profile(&id, serde_json::json!({"private": "PRIVATE_PROFILE"}))
            .await
            .unwrap());
        assert!(service.remove(&id).await.unwrap());
        assert!(service
            .deauthenticate(&id, Some("PRIVATE_TOKEN".into()))
            .await
            .is_err());
        let rows = capture.0.lock().unwrap();
        assert_eq!(
            rows.iter()
                .filter(|v| v.as_str() == "write_zero_rows")
                .count(),
            4
        );
        assert!(rows.iter().any(|v| v == "account_missing"));
        assert!(!rows.join(" ").contains("PRIVATE_"));
    }

    #[cfg(feature = "sqlite_relational_store")]
    async fn sqlite_service() -> (
        std::sync::Arc<crate::ProductOSAuthentication>,
        std::sync::Arc<product_os_store::ProductOSRelationalStore>,
        &'static Capture,
    ) {
        let config = product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sqlite,
            host: "PRIVATE_HOST".into(),
            port: 5432,
            secure: false,
            db_name: ":memory:".into(),
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
            connection_url: None,
        };
        let mut store = product_os_store::ProductOSRelationalStore::try_new(&config).unwrap();
        store.connect().await.unwrap();
        let store = std::sync::Arc::new(store);
        let capture = Box::leak(Box::new(Capture::default()));
        let mut auth_config = crate::Authentication::default();
        auth_config.one_time_code.allow_user_creation = true;
        let service = std::sync::Arc::new(crate::ProductOSAuthentication::new_with_log_trace(
            &auth_config,
            store.clone(),
            #[cfg(any(feature = "issue_token", feature = "authentication_layer"))]
            None,
            #[cfg(feature = "issue_token")]
            String::new(),
            LogTrace::from_static(capture),
        ));
        crate::setup_auth_store(store.clone(), Default::default(), service.clone())
            .await
            .unwrap();
        capture.0.lock().unwrap().clear();
        (service, store, capture)
    }

    #[cfg(feature = "sqlite_relational_store")]
    fn take_reason(capture: &Capture, expected: &str) {
        let mut rows = capture.0.lock().unwrap();
        assert!(
            rows.iter().any(|v| v == expected),
            "missing {expected}: {rows:?}"
        );
        assert!(!rows.join(" ").contains("PRIVATE_"));
        rows.clear();
    }

    #[cfg(feature = "sqlite_relational_store")]
    #[tokio::test]
    async fn diagnostic_sqlite_code_rejection_consumption_and_storage_faults() {
        let (service, store, capture) = sqlite_service().await;
        let init = service
            .init_one_time_code("PRIVATE_CODE@example.test", None)
            .await
            .unwrap();
        take_reason(capture, "code_stored_new_account");
        assert!(service
            .complete_one_time_code("PRIVATE_CODE@example.test", "PRIVATE_WRONG")
            .await
            .is_err());
        take_reason(capture, "code_mismatch");
        // A rejected attempt must not falsely claim persisted consumption.
        let user = service
            .complete_one_time_code("PRIVATE_CODE@example.test", &init.code)
            .await
            .unwrap();
        take_reason(capture, "code_consumption_update_returned");
        assert!(service
            .complete_one_time_code("PRIVATE_CODE@example.test", &init.code)
            .await
            .is_err());
        take_reason(capture, "code_missing");
        service.block(user.get_user_id()).await.unwrap();
        take_reason(capture, "write_rows_reported");
        assert!(service
            .init_one_time_code("PRIVATE_CODE@example.test", None)
            .await
            .is_err());
        take_reason(capture, "code_account_locked");
        store.execute_raw("CREATE TRIGGER fail_code_update BEFORE UPDATE ON ProductOSUsers BEGIN SELECT RAISE(ABORT, 'PRIVATE_DATABASE_FAILURE'); END").await.unwrap();
        assert!(service
            .init_one_time_code("PRIVATE_PARTIAL@example.test", None)
            .await
            .is_err());
        {
            let rows = capture.0.lock().unwrap();
            assert!(
                rows.iter().any(|v| v == "created"),
                "account insert already returned before the code-update failure"
            );
            assert!(rows.iter().any(|v| v == "code_update"));
            assert!(!rows.iter().any(|v| v == "code_stored_new_account"));
        }
        take_reason(capture, "storage_error");
        store
            .execute_raw("DROP TRIGGER fail_code_update")
            .await
            .unwrap();
        // Fail a real query after the limiter has succeeded; do not conflate it
        // with a missing account or malformed credential.
        store
            .execute_raw("DROP TABLE ProductOSUsers")
            .await
            .unwrap();
        assert!(service
            .init_one_time_code("PRIVATE_FAULT@example.test", None)
            .await
            .is_err());
        {
            let rows = capture.0.lock().unwrap();
            assert!(rows.iter().any(|v| v == "lookup"));
            assert!(!rows
                .iter()
                .any(|v| v == "account_missing" || v == "account_creation_disabled"));
        }
        take_reason(capture, "storage_error");
    }

    #[cfg(feature = "sqlite_relational_store")]
    #[tokio::test]
    async fn diagnostic_sqlite_password_state_and_rate_limit_failures() {
        let (service, store, capture) = sqlite_service().await;
        let user = service
            .create(
                "PRIVATE_PASSWORD@example.test".into(),
                serde_json::json!({}),
                Some("PRIVATE_PASSWORD".into()),
            )
            .await
            .unwrap();
        take_reason(capture, "created");
        assert!(service
            .authenticate_with_email_password("PRIVATE_PASSWORD@example.test", "PRIVATE_PASSWORD")
            .await
            .is_err());
        take_reason(capture, "login_state_denied");
        service.unblock(user.get_user_id()).await.unwrap();
        take_reason(capture, "write_rows_reported");
        assert!(service
            .authenticate_with_email_password("PRIVATE_PASSWORD@example.test", "PRIVATE_WRONG")
            .await
            .is_err());
        take_reason(capture, "password_rejected");
        service
            .authenticate_with_email_password("PRIVATE_PASSWORD@example.test", "PRIVATE_PASSWORD")
            .await
            .unwrap();
        take_reason(capture, "credential_verified");
        for _ in 0..3 {
            service
                .init_one_time_code("PRIVATE_LIMIT@example.test", None)
                .await
                .unwrap();
        }
        capture.0.lock().unwrap().clear();
        assert!(matches!(
            service
                .init_one_time_code("PRIVATE_LIMIT@example.test", None)
                .await,
            Err(crate::ProductOSAuthError::RateLimited)
        ));
        take_reason(capture, "rate_limited");
        store
            .execute_raw("DROP TABLE ProductOSAuthRateLimit")
            .await
            .unwrap();
        assert!(matches!(
            service
                .authenticate_with_email_password(
                    "PRIVATE_PASSWORD@example.test",
                    "PRIVATE_PASSWORD"
                )
                .await,
            Err(crate::ProductOSAuthError::StorageError(_))
        ));
        {
            let rows = capture.0.lock().unwrap();
            assert!(rows.iter().any(|v| v == "rate_limit_enforce"));
            assert!(!rows.iter().any(|v| v == "rate_limited"));
        }
        take_reason(capture, "storage_error");
    }

    #[cfg(feature = "sqlite_relational_store")]
    #[tokio::test]
    async fn diagnostic_sqlite_activation_causes_and_update_failure() {
        use crate::ephemeral_code::{activation_payload, StoredActivationCode};
        use product_os_store::ProductOSRelationalObject;
        let (service, store, capture) = sqlite_service().await;
        let valid_payload = activation_payload(&StoredActivationCode {
            code: "PRIVATE_ACTIVATION".into(),
            expires_at: chrono::Utc::now() + chrono::Duration::minutes(5),
        })
        .unwrap();
        let mut user = crate::ProductOSUser::new(
            "PRIVATE_ACTIVATION@example.test".into(),
            valid_payload.clone(),
            serde_json::json!({}),
        );
        store.insert(&user.relational_insert()).await.unwrap();
        let email = "PRIVATE_ACTIVATION@example.test".to_string();
        // Stored identities are normalized by the service, as with normal creation.
        // Create the direct fixture with the same normalization.
        store
            .execute_raw("UPDATE ProductOSUsers SET email = lower(email)")
            .await
            .unwrap();
        assert!(service
            .activate(email.clone(), "PRIVATE_WRONG".into())
            .await
            .is_err());
        take_reason(capture, "code_mismatch");
        assert!(service
            .activate(email.clone(), "PRIVATE_ACTIVATION".into())
            .await
            .unwrap());
        take_reason(capture, "activation_updated");
        // Activation is single-use; replay cannot disclose an active account.
        assert!(service
            .activate(email.clone(), "PRIVATE_ACTIVATION".into())
            .await
            .is_err());
        take_reason(capture, "already_activated");
        for (payload, expected) in [
            (
                activation_payload(&StoredActivationCode {
                    code: "PRIVATE_ACTIVATION".into(),
                    expires_at: chrono::Utc::now() - chrono::Duration::minutes(1),
                })
                .unwrap(),
                "code_expired",
            ),
            ("PRIVATE_MALFORMED".into(), "code_payload_invalid"),
        ] {
            user.update_status(crate::ProductOSUserStatus {
                status: crate::ProductOSUserStatusType::Created(payload),
            });
            // Update only status so the fixture cannot restore an unnormalized email.
            let instruction = crate::ProductOSUser::relational_update_custom(
                product_os_store::Fields::SpecificString(vec!["status".into()]),
                vec![product_os_store::Value::Json(
                    serde_json::to_value(user.get_status()).unwrap(),
                )],
                product_os_store::Expression::EqualTo(
                    "user_id".into(),
                    user.get_user_id().to_string(),
                ),
                None,
            );
            store.update(&instruction).await.unwrap();
            let result = service
                .activate(email.clone(), "PRIVATE_ACTIVATION".into())
                .await;
            assert!(
                matches!(result, Err(crate::ProductOSAuthError::PasswordError(message)) if message == "Incorrect username or activation code")
            );
            {
                let rows = capture.0.lock().unwrap();
                let expected_code = if expected == "code_payload_invalid" {
                    "product_os.authentication.operation.failed"
                } else {
                    "product_os.authentication.operation.rejected"
                };
                assert!(rows.iter().any(|value| value == expected_code));
            }
            take_reason(capture, expected);
        }
        // Restore a valid payload, then reject the activation write in SQLite.
        user.update_status(crate::ProductOSUserStatus {
            status: crate::ProductOSUserStatusType::Created(valid_payload),
        });
        store
            .update(&crate::ProductOSUser::relational_update_custom(
                product_os_store::Fields::SpecificString(vec!["status".into()]),
                vec![product_os_store::Value::Json(
                    serde_json::to_value(user.get_status()).unwrap(),
                )],
                product_os_store::Expression::EqualTo(
                    "user_id".into(),
                    user.get_user_id().to_string(),
                ),
                None,
            ))
            .await
            .unwrap();
        store.execute_raw("CREATE TRIGGER reject_activation_update BEFORE UPDATE ON ProductOSUsers BEGIN SELECT RAISE(ABORT, 'PRIVATE_ACTIVATION_DATABASE_ERROR'); END").await.unwrap();
        assert!(service
            .activate(email, "PRIVATE_ACTIVATION".into())
            .await
            .is_err());
        {
            let rows = capture.0.lock().unwrap();
            assert!(rows.iter().any(|v| v == "activation_update"));
            assert!(!rows.iter().any(|v| v == "activation_updated"));
        }
        take_reason(capture, "storage_error");
    }

    #[test]
    fn diagnostic_authentication_fields_causes_and_consumer_coverage() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        emit_completed(&trace, "account_create", "created");
        emit_write_returned(&trace, "profile_update", 0, std::time::Instant::now());
        emit_write_returned(&trace, "account_remove", 2, std::time::Instant::now());
        for reason in [
            "rate_limited",
            "email_not_allowed",
            "account_missing",
            "account_locked",
            "login_state_denied",
            "activation_code_rejected",
            "password_rejected",
        ] {
            emit_rejected(&trace, "credential_check", reason);
            match detail(reason).value {
                FieldValue::Explanation(value) => {
                    assert!(!value.as_str().contains("without more specific detail"))
                }
                _ => panic!("expected explanation"),
            }
        }
        for reason in [
            "activation_updated",
            "already_activated",
            "credential_verified",
        ] {
            emit_completed(&trace, "credential_check", reason);
            match detail(reason).value {
                FieldValue::Explanation(value) => {
                    assert!(!value.as_str().contains("without more specific detail"))
                }
                _ => panic!("expected explanation"),
            }
        }

        emit_failed(&trace, "email_code_delivery", "provider_error");
        emit_warning(&trace, "configuration", "unavailable");
        for reason in [
            "email_empty",
            "account_creation_disabled",
            "code_account_locked",
            "code_protection_failed",
            "code_missing",
            "code_payload_invalid",
            "code_expired",
            "code_mismatch",
            "code_stored",
            "code_stored_new_account",
            "code_consumption_update_returned",
            "provider_accepted",
            "delivery_not_configured",
            "delivery_feature_disabled",
        ] {
            match detail(reason).value {
                FieldValue::Explanation(value) => {
                    assert!(!value.as_str().contains("without more specific detail"))
                }
                _ => panic!("expected explanation"),
            }
        }
        let error = product_os_store::ProductOSStoreError::ConnectionError(
            "PRIVATE_DATABASE_DETAILS".into(),
        );
        emit_store_failed(&trace, "rate_limit_enforce", &error);
        let rows = capture.0.lock().unwrap();
        assert!(rows
            .iter()
            .any(|value| value == error.diagnostic_detail().0));
        assert!(!rows.join(" ").contains("PRIVATE_DATABASE_DETAILS"));
        for descriptor in ALL {
            assert_eq!(
                product_os_log_trace::tracing::validate_policy_coverage(
                    descriptor,
                    product_os_log_trace::tracing::product_os_server_default_policy(
                        descriptor.code.as_str()
                    ),
                    &[]
                ),
                Ok(())
            );
        }
    }
}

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
