//! Issuer token lifecycle observation. Credentials and identities never enter this module.

use crate::events;
use product_os_log_trace::{Event, EventDescriptor, EventField, Explanation, FieldValue, LogTrace};
use product_os_store::ProductOSStoreError;
use std::time::Instant;

pub(crate) struct Observation<'a> {
    trace: &'a LogTrace,
    operation: &'static str,
    stage: &'static str,
    reason: &'static str,
    rejected: bool,
    cause: Option<(&'static str, &'static str)>,
    rows_affected: Option<u64>,
    started: Instant,
    active: bool,
}

impl<'a> Observation<'a> {
    pub(crate) fn new(trace: &'a LogTrace, operation: &'static str) -> Self {
        Self {
            trace,
            operation,
            stage: "validation",
            reason: "operation_failed",
            rejected: false,
            cause: None,
            rows_affected: None,
            started: Instant::now(),
            active: true,
        }
    }

    pub(crate) fn rejected(&mut self, stage: &'static str, reason: &'static str) {
        self.stage = stage;
        self.reason = reason;
        self.rejected = true;
        self.cause = None;
    }

    pub(crate) fn failure(&mut self, stage: &'static str, reason: &'static str) {
        self.stage = stage;
        self.reason = reason;
        self.rejected = false;
        self.cause = None;
    }

    pub(crate) fn storage_error(&mut self, stage: &'static str, error: &ProductOSStoreError) {
        self.failure(stage, "storage_failed");
        self.cause = Some(error.diagnostic_detail());
    }

    pub(crate) fn rows_affected(&mut self, rows: u64) {
        self.rows_affected = Some(rows);
    }

    pub(crate) fn finish(&mut self, success: Option<(&'static str, &'static str)>) {
        let (descriptor, outcome) = match success {
            Some((stage, reason)) => {
                self.stage = stage;
                self.reason = reason;
                self.cause = None;
                (&events::TOKEN_LIFECYCLE_COMPLETED, "completed")
            }
            None if self.rejected => (&events::TOKEN_LIFECYCLE_REJECTED, "rejected"),
            None => (&events::TOKEN_LIFECYCLE_FAILED, "failed"),
        };
        self.emit(descriptor, outcome, self.reason, explanation(self.reason));
    }

    fn emit(
        &mut self,
        descriptor: &'static EventDescriptor,
        outcome: &'static str,
        reason: &'static str,
        detail: &'static str,
    ) {
        self.active = false;
        let explanation = |text| {
            FieldValue::Explanation(
                Explanation::from_reviewed(text).expect("reviewed token lifecycle guidance"),
            )
        };
        let mut fields = vec![
            EventField::new("operation", FieldValue::Code(self.operation)),
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("explanation", explanation(detail)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ];
        if let Some((reason, detail)) = self.cause {
            fields.push(EventField::new("cause_reason", FieldValue::Code(reason)));
            fields.push(EventField::new("cause_explanation", explanation(detail)));
        }
        if let Some(rows) = self.rows_affected {
            fields.push(EventField::new("rows_affected", FieldValue::Count(rows)));
        }
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}

fn explanation(reason: &str) -> &'static str {
    match reason {
        "client_mismatch" => "The authenticated client does not match the grant. The operation was rejected before issuing or rotating credentials.",
        "invalid_request_shape" => "A required request field was missing or had the wrong type. Credential and parameter values are excluded.",
        "client_unknown" => "The client lookup returned no registration. Check client registration; identifiers and credentials are excluded.",
        "client_authentication_failed" => "The supplied client credentials did not satisfy the registered client's authentication policy. Credential values are excluded.",
        "client_lookup_failed" => "The client registration lookup failed. Check the typed storage cause and backend availability.",
        "resource_mismatch" => "The requested resource did not match the recovered grant's audience. Resource values are excluded.",
        "scope_mismatch" => "The requested scope did not match the recovered grant. Scope values are excluded.",
        "grant_recovery_failed" => "Grant recovery did not return a usable result. Inspect the issuer's separate recovery and replay-revocation outcomes before retrying.",
        "rotation_not_confirmed" => "The issuer did not confirm rotation. Inspect its separate signing and storage outcomes before retrying; a write may have committed.",
        "revocation_not_confirmed" => "The issuer did not confirm revocation. Inspect the separate deletion outcome and storage before retrying.",
        "rotation_returned" => "The issuer returned rotated tokens to the local caller. This does not establish HTTP response delivery.",
        "revocation_returned" => "The issuer returned from the revocation operation. The credential may have matched no records; HTTP delivery remains unconfirmed.",
        "refresh_grant_expired" => "The recovered refresh grant was expired or lacked a valid expiry. No rotation was requested.",
        "grant_expired" => "The approved grant has expired. No credential was issued.",
        "reserved_claim" => "A supplied identity claim uses a reserved token claim name. Issuance was rejected without exposing claim contents.",
        "issuance_returned" => "Token signing and the storage insert returned successfully. The reported row count reflects the backend response.",
        "refresh_missing" => "No active refresh record matched the lookup. A missing record may be unknown, revoked, or already consumed.",
        "refresh_expired" => "The stored refresh grant has expired or has no valid expiry. It cannot be used for rotation.",
        "family_missing" => "The stored refresh grant has no valid family reference. Rotation was rejected; inspect legacy or incomplete records.",
        "grant_mismatch" => "The requested grant scope, audience, subject, or lifetime did not satisfy the stored grant. No rotation was committed by this branch.",
        "grant_decode_failed" => "The stored refresh grant could not be decoded. Check the stored scope and redirect URI format; no credential or stored values are included.",
        "signing_failed" => "Token signing failed. Check the issuer signing-key configuration and security provider; no credential is included.",
        "statement_failed" => "The rotation statement could not be prepared. Check storage configuration and query construction.",
        "storage_failed" => "The storage operation failed. Inspect the typed storage cause and backend health. A failed write or commit may have an unconfirmed durable outcome.",
        "family_delete_failed" => "A consumed refresh record matched, but its family deletion did not return successfully. Inspect the separate deletion outcome and storage before retrying.",
        "rotation_conflict" => "The conditional rotation did not update exactly one record. A concurrent use or removal may have occurred; replay revocation was attempted.",
        "history_missing" => "The rotation history insert did not confirm one row. Family revocation was attempted; inspect storage before retrying.",
        "rotation_committed" => "The rotation transaction returned with one updated record and one history record. Credentials are excluded.",
        "refresh_found" => "An unexpired refresh grant was recovered. Client and resource checks remain the caller's responsibility.",
        "delete_returned" => "The revocation delete returned successfully. It may have matched zero records and does not establish that a credential previously existed.",
        "history_not_found" => "No matching consumed refresh record was found. No family revocation was attempted.",
        "replay_revoked" => "A consumed refresh record matched and its family deletion returned successfully. The deletion may have matched zero active records.",
        _ => "The issuer operation did not return a more specific outcome. Inspect the recorded stage and protected backend diagnostics.",
    }
}

impl Drop for Observation<'_> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        if std::thread::panicking() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.emit(&events::TOKEN_LIFECYCLE_PANICKED, "unconfirmed", "panic_unwind",
                    "The issuer operation unwound before returning. A write may have committed; inspect storage before retrying. Panic details are excluded.");
            }));
        } else {
            self.emit(&events::TOKEN_LIFECYCLE_INTERRUPTED, "unconfirmed", "future_dropped",
                "The polled issuer operation ended before its result was observed. A write may have committed; inspect storage before retrying.");
        }
    }
}
