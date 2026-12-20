//! Reviewed HTTP boundary detail; never copies protocol payloads or error text.
use crate::events;
use product_os_log_trace::{Event, EventContext, EventField, Explanation, FieldValue, LogTrace};

pub(crate) fn emit(
    trace: &LogTrace,
    operation: &'static str,
    status: u16,
    reason: Option<&'static str>,
    internal_failure: bool,
    context: EventContext,
    original: Option<(u16, &'static str)>,
) {
    emit_with_cause(
        trace,
        operation,
        status,
        reason,
        internal_failure,
        context,
        original,
        None,
    );
}

pub(crate) fn emit_with_cause(
    trace: &LogTrace,
    operation: &'static str,
    status: u16,
    reason: Option<&'static str>,
    internal_failure: bool,
    context: EventContext,
    original: Option<(u16, &'static str)>,
    cause: Option<(&'static str, &'static str)>,
) {
    let failed = internal_failure || (500..=599).contains(&status);
    let rejected = reason.is_some() || (400..=499).contains(&status);
    let reason = reason.unwrap_or(if failed {
        "http_server_error"
    } else if rejected {
        "http_client_error"
    } else {
        "response_prepared"
    });
    let (descriptor, outcome) = if failed {
        (&events::ENDPOINT_FAILED, "failed")
    } else if rejected {
        (&events::ENDPOINT_REJECTED, "rejected")
    } else {
        (&events::ENDPOINT_COMPLETED, "response_prepared")
    };
    let explanation: std::borrow::Cow<'static, str> = match cause {
        Some((category, guidance)) => format!(
            "{} Storage cause {category}. {guidance}",
            detail(operation, reason)
        )
        .into(),
        None => detail(operation, reason).into(),
    };
    let mut fields = vec![
        EventField::new("operation", FieldValue::Code(operation)),
        EventField::new("status", FieldValue::StatusCode(status)),
        EventField::new("reason", FieldValue::Code(reason)),
        EventField::new(
            "stage",
            FieldValue::Code(match reason {
                "audit_record_failed" => "security_audit",
                "application_registration_store_failed" | "application_registration_conflict" => {
                    "application_registration"
                }
                "client_registration_store_failed"
                | "client_registration_conflict"
                | "client_secret_preparation_failed" => "client_registration",
                _ => "response_constructed",
            }),
        ),
        EventField::new("outcome", FieldValue::Code(outcome)),
        EventField::new(
            "explanation",
            FieldValue::Explanation(
                Explanation::from_reviewed(&explanation).expect("reviewed endpoint explanation"),
            ),
        ),
    ];
    if let Some((status, reason)) = original {
        fields.push(EventField::new(
            "original_status",
            FieldValue::StatusCode(status),
        ));
        fields.push(EventField::new("original_reason", FieldValue::Code(reason)));
    }
    let _ = trace.emit(&Event::new(descriptor, &fields).with_context(context));
}
fn detail(operation: &str, reason: &str) -> &'static str {
    match reason {
        "response_prepared" => match operation {
            "discovery" => "The discovery response was constructed. This does not establish client receipt or successful use of advertised endpoints.",
            "jwks" => "The public signing-key response was constructed. This does not establish client receipt or verification of a particular token.",
            "authorize" | "decision" => "The authorization or consent response was constructed. A redirect can continue the flow; response preparation alone does not establish token delivery or final resource authorization.",
            "token" | "token_json" => "The token endpoint response was constructed successfully. Client receipt and future token validity are not established by this event.",
            "device_code" => "The device authorization response was constructed. The user's subsequent approval and token exchange are separate steps.",
            "dynamic_registration" => "The client registration response was constructed. Delivery and subsequent authorization are not established; inspect persistence diagnostics for storage guarantees.",
            "revoke" => "The revocation endpoint constructed a successful response. This does not establish that the submitted credential previously existed; unknown credentials may also receive success.",
            "introspect" => "The introspection response was constructed. Client receipt and authorization of a particular resource or action remain separate checks.",
            _ => "An endpoint response was constructed. Delivery and durable downstream effects are not established.",
        },
        "audit_record_failed" => "The security-decision auditor did not acknowledge the record, so the prepared response was replaced with HTTP 503. Earlier endpoint effects may already exist; inspect audit storage and the original outcome before retrying.",
        "http_client_error" => "The endpoint constructed a client-error response. The HTTP status does not retain a more specific protocol cause; inspect endpoint validation diagnostics.",
        "http_server_error" | "server_error" => "The endpoint constructed a server-error response. Inspect endpoint and dependency diagnostics; the protocol code alone does not retain the underlying cause.",
        "oauth_endpoint_error" => "The OAuth endpoint adapter returned an error. Check endpoint configuration and flow requirements; this category does not retain the underlying library cause.",
        "response_header_error" => "A required response header could not be constructed. Check header-producing logic and value encoding; header values and error text are excluded.",
        "encoding_error" => "An encoding conversion failed while processing the endpoint. Check request encoding and response construction; the enum does not retain the exact failing conversion.",
        "form_error" => "The endpoint could not decode required form parameters. Check content type, form encoding and required fields; submitted values are excluded.",
        "query_error" => "The endpoint could not decode required query parameters. Check parameter syntax and required fields; the query string is excluded.",
        "body_error" => "The endpoint could not read or interpret its request body. Check body format and transport completion; body contents are excluded.",
        "authorization_error" => "The endpoint rejected authorization credentials or their encoding. Check the required authentication method and credential placement without logging credentials.",
        "authorization_denied" | "access_denied" => "The authorization response explicitly denied access. Check consent and authorization policy; response delivery and client follow-up are not established.",
        "oauth_protocol_error" => "The endpoint returned a recognized OAuth protocol error without a more specific retained category. Inspect the protocol step and client request shape.",
        "internal_error" => "The endpoint returned an opaque internal-error category. The response status and surrounding dependency events may help investigation; arbitrary error text is excluded.",
        "temporarily_unavailable" => "The endpoint reported temporary unavailability. Check dependent services and capacity before retrying; this category does not identify a precise dependency cause.",
        "invalid_client" => "The OAuth client was not accepted under the required authentication policy. Check registration and authentication method; identifiers and credentials are excluded.",
        "invalid_grant" => "The submitted grant was not accepted. Check expiry, prior use, revocation, redirect binding and PKCE requirements; this protocol code does not identify which check failed.",
        "unauthorized_client" => "The client is not permitted to use the requested flow. Check its registered grant and response-type policy.",
        "invalid_target" => "The requested resource or audience was not accepted. Check the client's permitted resource targets; target values are excluded.",
        "invalid_request" => "The request did not meet the endpoint's required parameter rules. Check missing, malformed or conflicting parameters without logging their values.",
        "invalid_scope" | "invalid_requested_scope" => "The requested scope could not be accepted or parsed. Check scope syntax and registration policy; scope values are excluded.",
        "invalid_token" => "Introspection reported an inactive or unacceptable token. The boundary does not distinguish absence, expiry or revocation; token material is excluded.",
        "storage_unavailable" => "Endpoint persistence was unavailable. Check store health and its typed diagnostics; this protocol category does not retain the database cause.",
        "invalid_client_metadata" | "invalid_metadata_shape" => "Client registration metadata did not match the required object shape or policy. Check the registration schema; document contents are excluded.",
        "invalid_redirect_uri" => "A redirect URI failed the registration policy. Check its required scheme and exact matching rules; the URI is excluded.",
        "missing_redirect_uris" => "Client registration omitted required redirect URIs. Supply the permitted callback list.",
        "too_many_redirect_uris" => "Client registration exceeded the permitted redirect-URI count. Reduce the list to the policy limit.",
        "duplicate_redirect_uris" => "Client registration supplied duplicate redirect URIs. Remove duplicates before registration.",
        "redirect_uri_not_allowlisted" => "A requested redirect URI did not exactly match the registration allowlist. Check configured callback policy without logging URI values.",
        "unsupported_grant_type" | "unsupported_or_duplicate_grant_types" => "The requested grant type is unsupported or the metadata repeats a grant type. Check supported grants and remove duplicate entries.",
        "unsupported_response_type" | "unsupported_response_types" => "The requested response type is unsupported by the endpoint or registration policy. Check the supported authorization flow.",
        "unsupported_token_endpoint_auth_method" => "Client registration requested an unsupported token authentication method. Check the public-client registration policy.",
        "public_client_must_not_send_client_secret" => "A public client registration supplied secret material. Remove the secret and use the required public-client flow; secret contents are excluded.",
        "public_refresh_token_rotation_not_supported" => "The registration requested public-client refresh behavior unsupported by this policy. Check supported grants and rotation support before enabling refresh.",
        "invalid_client_name" => "The registration's display name failed validation. Check its type, length and allowed characters; the value is excluded.",
        "invalid_client_uri" => "The registration's client URI failed validation. Check URI structure and permitted scheme; the value is excluded.",
        "invalid_scope_policy" => "The server's registration scope policy is invalid. Check configured allowed scopes before accepting registrations.",
        "requested_scope_not_allowed" => "The requested scope is outside the registration allowlist. Check requested capabilities against configured policy; scope values are excluded.",
        "application_registration_store_failed" => "Persisting the registration's application record failed. Check Store diagnostics; partial registration effects may exist and the client response is unavailable.",
        "client_registration_store_failed" => "Persisting the client registration failed. An application record may already exist; check Store diagnostics before retrying.",
        "application_registration_conflict" => "The existing application registration differs from the requested configuration. Client registration was not attempted.",
        "client_registration_conflict" => "The client registration conflicts with an existing record. The application registration may already exist.",
        "client_secret_preparation_failed" => "The client secret verifier could not be prepared. The application registration may already exist; credential values are excluded.",
        "unsupported_application_type" => "The requested application type is unsupported by the registration policy. Check the permitted public-client application types.",
        "invalid_registration_endpoint" => "The configured registration endpoint is invalid. Check the server endpoint configuration and required HTTPS URL structure.",
        "dcr_not_enabled" => "Dynamic client registration is not enabled on this server. Use a configured registration mechanism or explicitly configure the constrained DCR policy.",
        _ => "The endpoint reported an unclassified reason. Inspect the operation and response status; no raw payload is exported.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagnostic_endpoint_reason_contract_and_full_oauth_manifest_are_covered() {
        use product_os_log_trace::tracing::{
            product_os_server_default_policy, validate_policy_coverage,
        };
        for descriptor in events::ALL {
            validate_policy_coverage(
                descriptor,
                product_os_server_default_policy(descriptor.code.as_str()),
                &[],
            )
            .unwrap();
        }
        let reason_field = events::ENDPOINT_REJECTED
            .fields
            .iter()
            .find(|f| f.key == "reason")
            .unwrap();
        for reason in reason_field.allowed_codes {
            let text = detail("token", reason);
            assert!(
                !text.contains("unclassified reason"),
                "missing explanation: {reason}"
            );
            assert!(!Explanation::from_reviewed(text).unwrap().is_truncated());
        }
        let operation_field = events::ENDPOINT_COMPLETED
            .fields
            .iter()
            .find(|f| f.key == "operation")
            .unwrap();
        for operation in operation_field.allowed_codes {
            let text = detail(operation, "response_prepared");
            assert!(
                !text.starts_with("An endpoint response"),
                "missing success explanation: {operation}"
            );
        }
    }
}
