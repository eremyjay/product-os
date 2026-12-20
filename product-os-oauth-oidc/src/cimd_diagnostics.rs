//! Payload-free observations for metadata resolution and cache fallback.
use super::{CimdError, ResolvedCimdClient};
use crate::events;
use product_os_log_trace::{Event, EventDescriptor, EventField, Explanation, FieldValue, LogTrace};
use std::time::Instant;

pub(super) struct Resolution<'a> {
    trace: &'a LogTrace,
    started: Instant,
    active: bool,
    pub(super) stage: &'static str,
    pub(super) reason: Option<&'static str>,
    pub(super) cache_state: &'static str,
    pub(super) cache_write: &'static str,
    pub(super) cause_reason: Option<&'static str>,
    pub(super) document_bytes: Option<u64>,
    pub(super) max_age_ms: Option<u64>,
    pub(super) timeout_ms: u64,
}
impl<'a> Resolution<'a> {
    pub(super) fn new(trace: &'a LogTrace) -> Self {
        Self {
            trace,
            started: Instant::now(),
            active: true,
            stage: "client_id_validate",
            reason: None,
            cache_state: "not_checked",
            cache_write: "not_attempted",
            cause_reason: None,
            document_bytes: None,
            max_age_ms: None,
            timeout_ms: super::FETCH_ADMISSION_TIMEOUT
                .as_millis()
                .min(u64::MAX as u128) as u64,
        }
    }
    pub(super) fn finish(&mut self, result: &Result<ResolvedCimdClient, CimdError>) {
        self.active = false;
        let (descriptor, reason, outcome) = match result {
            Ok(_) => {
                let reason = self.reason.unwrap_or(
                    if self.cache_state == "unavailable" || self.cache_write == "unavailable" {
                        "cache_unavailable"
                    } else {
                        "metadata_validated"
                    },
                );
                if matches!(
                    reason,
                    "stale_cache_used" | "cache_fallback_used" | "cache_unavailable"
                ) {
                    (&events::CIMD_DEGRADED, reason, "degraded")
                } else {
                    (&events::CIMD_RESOLVED, reason, "resolved")
                }
            }
            Err(error) => {
                let reason = self.reason.unwrap_or(error.code());
                if matches!(
                    error,
                    CimdError::FetchFailed | CimdError::TemporarilyUnavailable
                ) || self.cause_reason == Some("dns_failed")
                {
                    (&events::CIMD_UNAVAILABLE, reason, "failed")
                } else {
                    (&events::CIMD_FAILED, reason, "rejected")
                }
            }
        };
        self.emit(descriptor, reason, outcome);
    }
    fn emit(
        &self,
        descriptor: &'static EventDescriptor,
        reason: &'static str,
        outcome: &'static str,
    ) {
        let mut fields = vec![
            EventField::new(
                "duration_ms",
                FieldValue::DurationMs(
                    self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
                ),
            ),
            EventField::new("reason", FieldValue::Code(reason)),
            EventField::new(
                "explanation",
                FieldValue::Explanation(
                    Explanation::from_reviewed(detail(reason, self.stage, self.cause_reason))
                        .expect("reviewed CIMD explanation"),
                ),
            ),
            EventField::new("stage", FieldValue::Code(self.stage)),
            EventField::new("outcome", FieldValue::Code(outcome)),
            EventField::new("cache_state", FieldValue::Code(self.cache_state)),
            EventField::new("cache_write", FieldValue::Code(self.cache_write)),
        ];
        if matches!(self.stage, "fetch_admission" | "metadata_fetch") {
            fields.push(EventField::new(
                "timeout_ms",
                FieldValue::DurationMs(self.timeout_ms),
            ));
        }
        if let Some(reason) = self.cause_reason {
            fields.push(EventField::new("cause_reason", FieldValue::Code(reason)));
        }
        if let Some(bytes) = self.document_bytes {
            fields.push(EventField::new("document_bytes", FieldValue::Count(bytes)));
        }
        if let Some(age) = self.max_age_ms {
            fields.push(EventField::new("max_age_ms", FieldValue::DurationMs(age)));
        }
        let _ = self.trace.emit(&Event::new(descriptor, &fields));
    }
}
impl Drop for Resolution<'_> {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        if std::thread::panicking() {
            self.emit(&events::CIMD_PANICKED, "panic_unwind", "unconfirmed");
        } else {
            self.emit(&events::CIMD_INTERRUPTED, "future_dropped", "unconfirmed");
        }
    }
}
fn detail(reason: &str, stage: &str, cause: Option<&str>) -> &'static str {
    if stage == "metadata_fetch" && !matches!(reason, "stale_cache_used" | "cache_fallback_used") {
        if let Some(explanation) = match cause {
            Some("dns_timeout") => Some("Name resolution exceeded its deadline. Check resolver availability; no HTTP request was sent."),
            Some("dns_failed") => Some("Name resolution failed. Check DNS configuration; no HTTP request was sent."),
            Some("dns_no_addresses") => Some("Name resolution returned no addresses. No HTTP request was sent."),
            Some("dns_too_many_addresses") => Some("Name resolution exceeded the permitted address count. No HTTP request was sent."),
            Some("destination_not_public") => Some("A resolved address was not permitted by the public destination policy. No HTTP request was sent."),
            Some("tls_provider_unavailable") => Some("The configured quantum TLS provider could not be installed. No HTTP request was sent."),
            Some("client_build_failed") => Some("The metadata HTTP client could not be built. Check its TLS and client configuration."),
            Some("request_timeout") => Some("The metadata HTTP request or response exceeded its deadline. Check upstream responsiveness."),
            Some("connect_failed") => Some("The metadata client could not connect to the pinned destination. Check network reachability and TLS configuration."),
            Some("request_failed") => Some("The metadata HTTP request failed before a usable response was received. Check client and upstream health."),
            Some("body_read_failed") => Some("The metadata response body could not be read. Check upstream connection health."),
            Some("document_too_large") => Some("The metadata response exceeded the permitted size. Check the published document size."),
            Some("http_status_rejected") => Some("The metadata endpoint returned a status other than the required success status. Check endpoint health and redirect policy."),
            Some("content_type_rejected") => Some("The metadata endpoint did not declare a permitted JSON media type. Check the published response headers."),
            _ => None,
        } {
            return explanation;
        }
    }
    if reason == "invalid_metadata" && stage == "metadata_validate" {
        return match cause {
            Some("client_id_mismatch") => "The metadata client identifier did not match the requested identifier. Check document publication; identifiers are excluded.",
            Some("client_secret_forbidden") => "The metadata included a client secret field. Public metadata clients cannot supply secret material.",
            Some("client_name_invalid") => "The optional client name was empty or exceeded the permitted length. Check the published metadata.",
            Some("redirect_count_invalid") => "The number of redirect URIs was outside the permitted range. Check the published metadata.",
            Some("grant_type_unsupported") => "The metadata did not specify only the supported authorization code grant. Check the published grant types.",
            Some("response_type_missing") => "The metadata did not include the required code response type. Check the published response types.",
            Some("client_auth_unsupported") => "The metadata requested an unsupported token endpoint authentication method. Public metadata clients must use none.",
            Some("redirect_uri_invalid") => "A redirect URI could not be parsed or contained disallowed components. Check its exact representation, user information and fragment.",
            Some("redirect_scheme_denied") => "A redirect URI did not use HTTPS or permitted loopback HTTP. Check the published redirect schemes.",
            _ => "The metadata failed client policy validation. Check redirect, grant, response and authentication settings.",
        };
    }
    match reason {
        "cache_hit" => "Previously validated metadata was returned from an unexpired cache entry. The remote document was not fetched again; this does not authorize a client or issue a token.",
        "metadata_validated" => "Fetched metadata passed resolver validation. Cache retention is reported separately; this does not authorize a client or issue a token.",
        "stale_cache_used" => "A temporary fetch failure caused recently expired, previously validated metadata to be returned under the existing stale-cache policy. Inspect the cause and upstream availability; freshness is not established.",
        "cache_fallback_used" => "A temporary fetch failure caused a concurrently available, previously validated cache entry to be returned. Inspect the cause and upstream availability; no successful refresh is claimed.",
        "cache_unavailable" => "Fetched metadata was validated, but a poisoned cache lock prevented cache access or retention. Inspect preceding panics; later calls may need another fetch. The resolver returned metadata without repairing the cache.",
        "fetch_slot_timeout" => "Metadata fetch admission exceeded its two-second deadline. Check resolver concurrency and slow outstanding fetches; no fetch was started by this call.",
        "fetch_slots_closed" => "The metadata fetch semaphore was closed. Check resolver lifecycle and shutdown; no fetch was started by this call.",
        "fetch_timeout" => "The metadata fetch exceeded the resolver's configured deadline and no usable fallback was returned. Check upstream responsiveness and network conditions; the deadline does not identify a precise network cause.",
        "invalid_client_id" => "The client identifier failed the CIMD URL policy. Check HTTPS URL structure and permitted identifier components; the identifier is excluded from this event.",
        "unsafe_destination" => "The fetcher rejected name resolution or destination safety. Check public address resolution and redirect policy; do not bypass destination protections.",
        "fetch_failed" => "The metadata fetcher failed under its retrieval policy. Check HTTP client configuration and fetcher diagnostics; this typed result does not preserve a more specific transport cause.",
        "temporarily_unavailable" => "A temporary metadata fetch failure occurred and no usable fallback was returned. Check network and upstream availability; the fetcher does not retain a precise lower-level cause.",
        "client_id_mismatch" => "The returned metadata client_id did not exactly match the requested identifier. Check document publication and identifier consistency; both values are excluded.",
        "invalid_metadata" => match stage {
            "document_size" => "The metadata document exceeded the resolver's size limit. Check document size against the configured policy; document contents are excluded.",
            "json_decode" => "The fetched metadata was not valid JSON. Check document publication and encoding; parser text and document contents are excluded.",
            "document_shape" => "The JSON metadata was not an object. Publish an object matching the CIMD schema; contents are excluded.",
            "metadata_decode" => "The metadata object could not be decoded into the required schema. Check field presence and types; values and parser text are excluded.",
            _ => "The metadata failed the current client policy. Check redirect URIs, grant/response types, authentication method and secret restrictions; the current error does not distinguish every validation rule.",
        },
        "future_dropped" => "The polled metadata resolution was dropped before a result was observed. Caller cancellation, timeout or shutdown may cause this; no authorization outcome or cache rollback is inferred.",
        "panic_unwind" => "Metadata resolution unwound before returning. Inspect the resolver and fetcher at the recorded stage; cache effects are unconfirmed and panic payloads are excluded.",
        _ => "Metadata resolution ended with an unclassified category. Inspect the recorded stage; no raw identifier or document content is included.",
    }
}
