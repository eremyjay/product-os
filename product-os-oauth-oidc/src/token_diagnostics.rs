//! Authority validation diagnostics; never owns or emits token/identity material.
use crate::{events, AccessTokenAuthenticationError, ProductOSOIDCAccessToken};
use product_os_log_trace::{
    Event, EventContext, EventDescriptor, EventField, Explanation, FieldValue, LogTrace,
};
use std::time::Instant;

pub(crate) struct Detail {
    pub(crate) stage: &'static str,
    pub(crate) reason: &'static str,
    pub(crate) cause: Option<(&'static str, &'static str)>,
}
impl Default for Detail {
    fn default() -> Self {
        Self {
            stage: "token_lookup",
            reason: "invalid_or_expired",
            cause: None,
        }
    }
}
pub(crate) struct Observation<'a> {
    trace: &'a LogTrace,
    context: EventContext,
    started: Instant,
    active: bool,
    pub(crate) detail: Detail,
}
impl<'a> Observation<'a> {
    pub(crate) fn new(trace: &'a LogTrace, context: EventContext) -> Self {
        Self {
            trace,
            context,
            started: Instant::now(),
            active: true,
            detail: Detail::default(),
        }
    }
    pub(crate) fn finish(
        &mut self,
        result: &Result<ProductOSOIDCAccessToken, AccessTokenAuthenticationError>,
    ) {
        self.active = false;
        let (descriptor, outcome) = match result {
            Ok(_) => (&events::ACCESS_TOKEN_AUTHENTICATED, "authenticated"),
            Err(AccessTokenAuthenticationError::InvalidOrExpired) => {
                (&events::ACCESS_TOKEN_REJECTED, "rejected")
            }
            Err(AccessTokenAuthenticationError::StorageUnavailable) => {
                (&events::ACCESS_TOKEN_FAILED, "failed")
            }
        };
        self.emit(descriptor, self.detail.reason, outcome);
    }
    fn emit(
        &self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        outcome: &'static str,
    ) {
        let explanation = match reason {
            "token_active" => "The stored access grant is unexpired and its client registration exists. This does not independently authorize a resource, audience or scope; callers must apply those checks.",
            "token_missing" => "No access-token record matched the credential digest. Unknown, revoked or already removed credentials cannot be distinguished by this lookup; no revocation cause is inferred.",
            "token_expired" => "The stored access grant has reached its expiry. Use the supported client renewal flow; the credential and expiry value are excluded.",
            "client_unregistered" => "The access grant exists and is unexpired, but its client registration is absent. Check registration removal or partial cleanup; the surviving token is not accepted.",
            "token_lookup_failed" => "Access-token storage lookup or row conversion failed. Authentication could not be decided; inspect the typed storage cause and store health.",
            "client_lookup_failed" => "Client registration lookup or row conversion failed after the token expiry check. Authentication could not be decided; inspect the typed storage cause and store health.",
            "future_dropped" => "Polled access-token validation was dropped before a result. Cancellation, timeout or shutdown may cause this; no authentication, revocation or authorization decision is established.",
            "panic_unwind" => "Access-token validation unwound before a result. Inspect the recorded stage and dependencies; panic payloads and credentials are excluded.",
            _ => "Access-token validation rejected the credential without a more specific retained branch. No credential or identity material is included.",
        };
        let text = |s| {
            FieldValue::Explanation(
                Explanation::from_reviewed(s).expect("reviewed token explanation"),
            )
        };
        let mut fields = vec![
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new("stage", FieldValue::Code(self.detail.stage)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new("explanation", text(explanation)),
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
        ];
        if let Some((reason, explanation)) = self.detail.cause {
            fields.push(EventField::new("cause_reason", FieldValue::Code(reason)));
            fields.push(EventField::new("cause_explanation", text(explanation)));
        }
        let _ = self
            .trace
            .emit(&Event::new(descriptor, &fields).with_context(self.context));
    }
}
impl Drop for Observation<'_> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        if std::thread::panicking() {
            self.emit(
                &events::ACCESS_TOKEN_PANICKED,
                "panic_unwind",
                "unconfirmed",
            );
        } else {
            self.emit(
                &events::ACCESS_TOKEN_INTERRUPTED,
                "future_dropped",
                "unconfirmed",
            );
        }
    }
}
