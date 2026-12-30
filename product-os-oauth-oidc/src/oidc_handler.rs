//! OIDC HTTP route registration.

use crate::{OAuthResponse, ProductOSOIDCServer, SecurityDecisionOutcome, SecurityDecisionRecord};
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine as _;
use product_os_router::shared::{
    Form, HeaderMap, IntoResponse, Json, MethodRouter, Query, Response, State,
};
use product_os_router::{ProductOSRouter, SourceRateLimitLayer};
use std::collections::HashMap;
use std::sync::Arc;

type Parameters = HashMap<String, String>;

fn join(base_path: &str, suffix: &str) -> String {
    format!("{}/{}", base_path.trim_end_matches('/'), suffix)
}

fn error_kind(error: &crate::WebError) -> &'static str {
    match error {
        crate::WebError::Endpoint(_) => "oauth_endpoint_error",
        crate::WebError::Header(_) => "response_header_error",
        crate::WebError::Encoding => "encoding_error",
        crate::WebError::Form => "form_error",
        crate::WebError::Query => "query_error",
        crate::WebError::Body => "body_error",
        crate::WebError::Authorization => "authorization_error",
        crate::WebError::InternalError(Some(error)) => match error.as_str() {
            "invalid_request" => "invalid_request",
            "invalid_client" => "invalid_client",
            "invalid_grant" => "invalid_grant",
            "unauthorized_client" => "unauthorized_client",
            "unsupported_grant_type" => "unsupported_grant_type",
            "invalid_scope" => "invalid_scope",
            "unsupported_response_type" => "unsupported_response_type",
            "access_denied" => "access_denied",
            "invalid_target" => "invalid_target",
            "temporarily_unavailable" => "temporarily_unavailable",
            "server_error" => "server_error",
            _ => "internal_error",
        },
        crate::WebError::InternalError(_) => "internal_error",
        crate::WebError::TemporarilyUnavailable => "temporarily_unavailable",
    }
}

async fn response(
    server: &ProductOSOIDCServer,
    operation: &'static str,
    result: Result<OAuthResponse, crate::WebError>,
    headers: &HeaderMap,
) -> Response {
    let context = request_context(headers);
    let (mut output, reason, internal_failure, decision) = match result {
        Ok(response) => {
            let status = response.status();
            let (outcome, reason) = success_decision(operation, &response);
            (response.into_response(), reason, false, (status, outcome))
        }
        Err(error) => {
            let reason = error_kind(&error);
            let internal_failure = matches!(
                &error,
                crate::WebError::InternalError(None) | crate::WebError::TemporarilyUnavailable
            );
            let output = ProductOSOIDCServer::process_error(error);
            let status = output.status();
            let outcome = if internal_failure || status.is_server_error() {
                SecurityDecisionOutcome::Error
            } else {
                SecurityDecisionOutcome::Denied
            };
            (output, reason, internal_failure, (status, outcome))
        }
    };

    if !matches!(operation, "discovery" | "decision")
        && server
            .record_security_decision(SecurityDecisionRecord::new(
                operation,
                decision.1,
                reason,
                "oauth_protocol",
                Some(decision.0.as_u16()),
                context.request_id,
            ))
            .await
            .is_err()
    {
        output = product_os_router::shared::StatusCode::SERVICE_UNAVAILABLE.into_response();
        output
            .headers_mut()
            .insert("cache-control", "no-store".parse().unwrap());
        server.emit_http_event(
            operation,
            output.status().as_u16(),
            Some("audit_record_failed"),
            true,
            context,
            Some((decision.0.as_u16(), reason)),
        );
    } else {
        server.emit_http_event(
            operation,
            output.status().as_u16(),
            if decision.1 == SecurityDecisionOutcome::Allowed {
                None
            } else {
                Some(reason)
            },
            internal_failure,
            context,
            None,
        );
    }
    output
}

fn success_decision(
    operation: &'static str,
    response: &OAuthResponse,
) -> (SecurityDecisionOutcome, &'static str) {
    if matches!(operation, "introspect") {
        if response
            .body_str()
            .and_then(|body| serde_json::from_str::<serde_json::Value>(body).ok())
            .and_then(|body| body.get("active").and_then(serde_json::Value::as_bool))
            == Some(false)
        {
            return (SecurityDecisionOutcome::Denied, "invalid_token");
        }
    }
    if matches!(operation, "authorize" | "decision") {
        let denied = response
            .header_str("location")
            .and_then(|location| url::Url::parse(location).ok())
            .is_some_and(|location| {
                location
                    .query_pairs()
                    .any(|(key, value)| key == "error" && value == "access_denied")
            });
        if denied {
            return (SecurityDecisionOutcome::Denied, "authorization_denied");
        }
    }
    if response.status().is_server_error() {
        return (SecurityDecisionOutcome::Error, "http_server_error");
    }
    if response.status().is_client_error() {
        return (SecurityDecisionOutcome::Denied, "http_client_error");
    }
    (SecurityDecisionOutcome::Allowed, "decision_allowed")
}

fn request_context(headers: &HeaderMap) -> product_os_log_trace::EventContext {
    let request_id = headers
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| uuid::Uuid::parse_str(value).ok())
        .map(|value| product_os_log_trace::Identifier(*value.as_bytes()));
    product_os_log_trace::EventContext {
        request_id,
        trace_id: None,
        span_id: None,
        operation_id: None,
    }
}

/// Give nested issuer and resolver events the same validated request context
/// as the HTTP response. Shared stores and caches remain shared across clones.
fn request_scoped_server(server: &ProductOSOIDCServer, headers: &HeaderMap) -> ProductOSOIDCServer {
    server.clone().with_log_trace(
        server
            .log_trace
            .clone()
            .with_context(request_context(headers)),
    )
}

fn introspection_credentials(
    headers: &HeaderMap,
    mut body: Parameters,
) -> Result<Parameters, crate::WebError> {
    let Some(authorization) = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
    else {
        return Ok(body);
    };
    let (scheme, encoded) = authorization
        .split_once(' ')
        .ok_or(crate::WebError::Authorization)?;
    if !scheme.eq_ignore_ascii_case("Basic")
        || encoded.is_empty()
        || body.contains_key("client_id")
        || body.contains_key("client_secret")
    {
        return Err(crate::WebError::Authorization);
    }
    let decoded = BASE64_STANDARD
        .decode(encoded)
        .map_err(|_| crate::WebError::Authorization)?;
    let credentials = std::str::from_utf8(&decoded).map_err(|_| crate::WebError::Authorization)?;
    let (encoded_client_id, encoded_client_secret) = credentials
        .split_once(':')
        .ok_or(crate::WebError::Authorization)?;
    body.insert(
        "client_id".into(),
        decode_basic_form_value(encoded_client_id)?,
    );
    body.insert(
        "client_secret".into(),
        decode_basic_form_value(encoded_client_secret)?,
    );
    Ok(body)
}

fn decode_basic_form_value(value: &str) -> Result<String, crate::WebError> {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' => {
                let is_hex = |byte: u8| byte.is_ascii_hexdigit();
                if index + 2 >= bytes.len()
                    || !is_hex(bytes[index + 1])
                    || !is_hex(bytes[index + 2])
                {
                    return Err(crate::WebError::Authorization);
                }
                index += 3;
            }
            byte if byte.is_ascii_alphanumeric()
                || matches!(byte, b'*' | b'-' | b'.' | b'_' | b'+') =>
            {
                index += 1;
            }
            _ => return Err(crate::WebError::Authorization),
        }
    }
    url::form_urlencoded::parse(format!("value={value}").as_bytes())
        .next()
        .map(|(_, value)| value.into_owned())
        .ok_or(crate::WebError::Authorization)
}

async fn introspection_response(
    server: &ProductOSOIDCServer,
    headers: &HeaderMap,
    result: Result<OAuthResponse, crate::WebError>,
) -> Response {
    let mut output = response(server, "introspect", result, headers).await;
    output
        .headers_mut()
        .insert("cache-control", "no-store".parse().unwrap());
    output
        .headers_mut()
        .insert("pragma", "no-cache".parse().unwrap());
    output
}

async fn configuration(
    State(server): State<Arc<ProductOSOIDCServer>>,
    Query(query): Query<Parameters>,
    headers: HeaderMap,
) -> Response {
    response(
        &server,
        "discovery",
        server.configuration(query).await,
        &headers,
    )
    .await
}

async fn jwks(State(server): State<Arc<ProductOSOIDCServer>>, headers: HeaderMap) -> Response {
    response(&server, "jwks", server.jwks().await, &headers).await
}

async fn authorize(
    State(server): State<Arc<ProductOSOIDCServer>>,
    Query(query): Query<Parameters>,
    headers: HeaderMap,
) -> Response {
    response(
        &server,
        "authorize",
        server.authorize(query).await,
        &headers,
    )
    .await
}

#[cfg(feature = "dcr")]
async fn dcr_register(
    State(server): State<Arc<ProductOSOIDCServer>>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let (registration, storage_detail) = server.register_dynamic_client_observed(body).await;
    let (status, value, reason, internal_failure) = match registration {
        Ok(registration) => (
            product_os_router::shared::StatusCode::CREATED,
            registration.metadata,
            None,
            false,
        ),
        Err(crate::DcrError::InvalidClientMetadata(reason)) => (
            product_os_router::shared::StatusCode::BAD_REQUEST,
            serde_json::json!({"error":"invalid_client_metadata"}),
            Some(reason),
            false,
        ),
        Err(crate::DcrError::Unavailable(reason)) => (
            product_os_router::shared::StatusCode::SERVICE_UNAVAILABLE,
            serde_json::json!({"error":"server_error"}),
            Some(reason),
            true,
        ),
    };
    let mut output = Json(value).into_response();
    *output.status_mut() = status;
    output
        .headers_mut()
        .insert("cache-control", "no-store".parse().unwrap());
    let context = request_context(&headers);
    if server
        .record_security_decision(SecurityDecisionRecord::new(
            "dynamic_registration",
            if status.is_server_error() {
                SecurityDecisionOutcome::Error
            } else if status.is_success() {
                SecurityDecisionOutcome::Allowed
            } else {
                SecurityDecisionOutcome::Denied
            },
            reason.unwrap_or("decision_allowed"),
            "oauth_client_registration",
            Some(status.as_u16()),
            context.request_id,
        ))
        .await
        .is_err()
    {
        let mut unavailable =
            product_os_router::shared::StatusCode::SERVICE_UNAVAILABLE.into_response();
        unavailable
            .headers_mut()
            .insert("cache-control", "no-store".parse().unwrap());
        server.emit_http_event(
            "dynamic_registration",
            unavailable.status().as_u16(),
            Some("audit_record_failed"),
            true,
            context,
            Some((status.as_u16(), reason.unwrap_or("decision_allowed"))),
        );
        return unavailable;
    }
    crate::http_diagnostics::emit_with_cause(
        &server.log_trace,
        "dynamic_registration",
        output.status().as_u16(),
        reason,
        internal_failure,
        context,
        None,
        storage_detail,
    );
    output
}

async fn token(
    State(server): State<Arc<ProductOSOIDCServer>>,
    Query(query): Query<Parameters>,
    headers: HeaderMap,
    Form(body): Form<Parameters>,
) -> Response {
    let server = request_scoped_server(&server, &headers);
    response(
        &server,
        "token",
        server.token(query, serde_json::json!(body)).await,
        &headers,
    )
    .await
}

async fn token_json(
    State(server): State<Arc<ProductOSOIDCServer>>,
    Query(query): Query<Parameters>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let server = request_scoped_server(&server, &headers);
    response(
        &server,
        "token_json",
        server.token(query, body).await,
        &headers,
    )
    .await
}

async fn device_code(
    State(server): State<Arc<ProductOSOIDCServer>>,
    Query(query): Query<Parameters>,
    headers: HeaderMap,
    Form(body): Form<Parameters>,
) -> Response {
    response(
        &server,
        "device_code",
        server.device_code(query, serde_json::json!(body)).await,
        &headers,
    )
    .await
}

async fn decision(
    State(server): State<Arc<ProductOSOIDCServer>>,
    headers: HeaderMap,
    Query(query): Query<Parameters>,
    Form(body): Form<Parameters>,
) -> Response {
    response(
        &server,
        "decision",
        server
            .decision_from_authenticated_request(query, serde_json::json!(body), &headers)
            .await,
        &headers,
    )
    .await
}

async fn revoke(
    State(server): State<Arc<ProductOSOIDCServer>>,
    Query(query): Query<Parameters>,
    headers: HeaderMap,
    Form(body): Form<Parameters>,
) -> Response {
    let server = request_scoped_server(&server, &headers);
    response(
        &server,
        "revoke",
        server.revoke(query, serde_json::json!(body)).await,
        &headers,
    )
    .await
}

async fn revoke_json(
    State(server): State<Arc<ProductOSOIDCServer>>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let server = request_scoped_server(&server, &headers);
    response(
        &server,
        "revoke",
        server.revoke(HashMap::new(), body).await,
        &headers,
    )
    .await
}

async fn introspect(
    State(server): State<Arc<ProductOSOIDCServer>>,
    headers: HeaderMap,
    Form(body): Form<Parameters>,
) -> Response {
    let result = match introspection_credentials(&headers, body) {
        Ok(body) => server.introspect_rfc7662(body).await,
        Err(error) => Err(error),
    };
    introspection_response(&server, &headers, result).await
}

async fn introspect_json(
    State(server): State<Arc<ProductOSOIDCServer>>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    let result = server.introspect_rfc7662_json(body).await;
    introspection_response(&server, &headers, result).await
}

/// Registers concrete OAuth/OIDC endpoints below `base_path`.
///
/// Token-facing endpoints accept OAuth-standard form payloads. `/token.json`
/// is available to trusted Product OS callers which already use JSON; it is not
/// a replacement for the interoperable `/token` endpoint.
pub fn register_oidc_routes(
    base_path: &str,
    router: &mut ProductOSRouter,
    server: Arc<ProductOSOIDCServer>,
) {
    let limiter = SourceRateLimitLayer::authentication(
        ["authorize", "register", "token", "device/code", "decision"]
            .into_iter()
            .map(|suffix| join(base_path, suffix))
            .collect(),
    );
    router.add_route(
        join(base_path, ".well-known/openid-configuration").as_str(),
        MethodRouter::new()
            .get(configuration)
            .with_state(server.clone()),
    );
    router.add_route(
        join(base_path, "jwks").as_str(),
        MethodRouter::new().get(jwks).with_state(server.clone()),
    );
    router.add_route(
        join(base_path, "authorize").as_str(),
        MethodRouter::new()
            .get(authorize)
            .with_state(server.clone()),
    );
    #[cfg(feature = "dcr")]
    if server.dcr_supported() {
        router.add_route(
            join(base_path, "register").as_str(),
            MethodRouter::new()
                .post(dcr_register)
                .with_state(server.clone()),
        );
    }
    router.add_route(
        join(base_path, "token").as_str(),
        MethodRouter::new().post(token).with_state(server.clone()),
    );
    router.add_route(
        join(base_path, "token.json").as_str(),
        MethodRouter::new()
            .post(token_json)
            .with_state(server.clone()),
    );
    router.add_route(
        join(base_path, "device/code").as_str(),
        MethodRouter::new()
            .post(device_code)
            .with_state(server.clone()),
    );
    router.add_route(
        join(base_path, "decision").as_str(),
        MethodRouter::new()
            .post(decision)
            .with_state(server.clone()),
    );
    router.add_route(
        join(base_path, "revoke").as_str(),
        MethodRouter::new().post(revoke).with_state(server.clone()),
    );
    router.add_route(
        join(base_path, "revoke.json").as_str(),
        MethodRouter::new()
            .post(revoke_json)
            .with_state(server.clone()),
    );
    router.add_route(
        join(base_path, "introspect").as_str(),
        MethodRouter::new()
            .post(introspect)
            .with_state(server.clone()),
    );
    router.add_route(
        join(base_path, "introspect.json").as_str(),
        MethodRouter::new().post(introspect_json).with_state(server),
    );
    #[cfg(all(
        feature = "pathway-service",
        feature = "framework_flow",
        not(feature = "framework_axum")
    ))]
    router.add_pathway_wrapper(limiter, |_| {
        product_os_router::pathway::RequestContext::new()
    });
    #[cfg(not(all(
        feature = "pathway-service",
        feature = "framework_flow",
        not(feature = "framework_axum")
    )))]
    router.add_shared_middleware(limiter);
}

#[cfg(test)]
mod diagnostic_endpoint_tests {
    use super::*;
    use oxide_auth::frontends::dev::WebResponse;
    use product_os_log_trace::tracing::{
        product_os_server_default_policy, validate_policy_coverage, EventLevel,
    };
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    #[cfg(feature = "dcr")]
    use product_os_store::ProductOSRelationalStore;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, EventLevel, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            assert_eq!(event.context, request_context(&headers()));
            let policy = product_os_server_default_policy(event.descriptor.code.as_str()).unwrap();
            validate_policy_coverage(event.descriptor, Some(policy), &[]).unwrap();
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().into(),
                policy.level,
                event
                    .fields
                    .iter()
                    .map(|field| {
                        (
                            field.key.into(),
                            match field.value {
                                FieldValue::Code(v) => v.into(),
                                FieldValue::StatusCode(v) => v.to_string(),
                                FieldValue::DurationMs(v) | FieldValue::Count(v) => v.to_string(),
                                FieldValue::Explanation(v) => v.as_str().into(),
                                _ => panic!("unexpected endpoint field"),
                            },
                        )
                    })
                    .collect(),
            ));
            Ok(())
        }
    }
    #[derive(Default)]
    struct Audit {
        fail: bool,
        records: Mutex<Vec<SecurityDecisionRecord>>,
    }
    #[async_trait::async_trait]
    impl crate::SecurityDecisionAuditor for Audit {
        async fn record_decision(
            &self,
            record: SecurityDecisionRecord,
        ) -> Result<(), crate::SecurityAuditError> {
            self.records.lock().unwrap().push(record);
            if self.fail {
                Err(crate::SecurityAuditError)
            } else {
                Ok(())
            }
        }
    }
    fn headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-request-id",
            "00000000-0000-0000-0000-000000000007".parse().unwrap(),
        );
        headers.insert("authorization", "PRIVATE_CREDENTIAL".parse().unwrap());
        headers
    }
    fn server(capture: &'static Capture, audit: Arc<Audit>) -> ProductOSOIDCServer {
        let store = product_os_store::ProductOSRelationalStore::try_new(
            &product_os_store::RelationalStore {
                enabled: true,
                kind: product_os_store::RelationalKind::Sink,
                ..Default::default()
            },
        )
        .unwrap();
        ProductOSOIDCServer::new(
            "PRIVATE_ISSUER".into(),
            serde_json::json!({}),
            Arc::new(store),
        )
        .with_log_trace(LogTrace::from_static(capture))
        .with_security_decision_auditor(audit)
    }
    fn assert_last(capture: &Capture, suffix: &str, reason: &str, level: EventLevel) {
        let rows = capture.0.lock().unwrap();
        let row = rows.last().unwrap();
        assert_eq!(row.0, format!("product_os.oauth.endpoint.{suffix}"));
        assert_eq!(row.1, level);
        assert!(
            row.2.contains(&("reason".into(), reason.into())),
            "{rows:?}"
        );
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }

    #[cfg(feature = "dcr")]
    #[tokio::test]
    async fn dcr_reports_registration_conflict_and_typed_storage_failure() {
        let capture = Box::leak(Box::new(Capture::default()));
        let config = product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sqlite,
            db_name: ":memory:".into(),
            ..Default::default()
        };
        let application = crate::ProductOSOIDC2Application {
            app_id: "PRIVATE_APP".into(),
            consent_url: url::Url::parse("https://private.example/consent").unwrap(),
            default_scope: "openid".into(),
            transaction_lifetime_minutes: 5,
            grant_lifetime_minutes: 10,
            refresh_lifetime_minutes: 0,
        };
        let policy = crate::DcrPolicy {
            application: application.clone(),
            registration_endpoint: "https://private.example/register".into(),
            allowed_redirect_uris: vec!["https://private.example/callback".into()],
            allowed_scopes: "openid".into(),
            transaction_lifetime_minutes: 5,
            grant_lifetime_minutes: 10,
            refresh_lifetime_minutes: 0,
        };
        let request = || serde_json::json!({"redirect_uris": ["https://private.example/callback"]});
        let disconnected = ProductOSOIDCServer::new(
            "PRIVATE_ISSUER".into(),
            serde_json::json!({}),
            Arc::new(ProductOSRelationalStore::try_new(&config).unwrap()),
        )
        .with_dcr_support(policy.clone());
        let (result, cause) = disconnected
            .register_dynamic_client_observed(request())
            .await;
        assert!(matches!(
            result,
            Err(crate::DcrError::Unavailable(
                "application_registration_store_failed"
            ))
        ));
        assert!(cause.is_some());
        let disconnected = Arc::new(
            disconnected
                .with_log_trace(LogTrace::from_static(capture))
                .with_security_decision_auditor(Arc::new(Audit::default())),
        );
        let response = dcr_register(State(disconnected), headers(), Json(request())).await;
        assert_eq!(response.status().as_u16(), 503);
        assert_last(
            capture,
            "failed",
            "application_registration_store_failed",
            EventLevel::Error,
        );
        {
            let rows = capture.0.lock().unwrap();
            let fields = &rows.last().unwrap().2;
            assert!(fields.contains(&("stage".into(), "application_registration".into())));
            assert!(fields
                .iter()
                .any(|(key, value)| key == "explanation" && value.contains("Storage cause")));
        }

        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        store.connect().await.unwrap();
        let store = Arc::new(store);
        crate::setup_oidc_store(store.clone()).await.unwrap();
        let server =
            ProductOSOIDCServer::new("PRIVATE_ISSUER".into(), serde_json::json!({}), store);
        server.register_application(application).await.unwrap();
        let mut conflicting = policy;
        conflicting.application.grant_lifetime_minutes += 1;
        let server = Arc::new(
            server
                .with_dcr_support(conflicting)
                .with_log_trace(LogTrace::from_static(capture))
                .with_security_decision_auditor(Arc::new(Audit::default())),
        );
        let response = dcr_register(State(server), headers(), Json(request())).await;
        assert_eq!(response.status().as_u16(), 503);
        assert_last(
            capture,
            "failed",
            "application_registration_conflict",
            EventLevel::Error,
        );
    }

    #[tokio::test]
    async fn nested_refresh_and_revoke_events_keep_separate_request_contexts() {
        use product_os_log_trace::{EventContext, Identifier};
        #[derive(Default)]
        struct ContextCapture(Mutex<Vec<(String, EventContext)>>);
        impl EventHook for ContextCapture {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                self.0
                    .lock()
                    .unwrap()
                    .push((event.descriptor.code.as_str().into(), event.context));
                Ok(())
            }
        }
        let capture = Box::leak(Box::new(ContextCapture::default()));
        let store = product_os_store::ProductOSRelationalStore::try_new(
            &product_os_store::RelationalStore {
                enabled: true,
                kind: product_os_store::RelationalKind::Sink,
                ..Default::default()
            },
        )
        .unwrap();
        let server = Arc::new(
            ProductOSOIDCServer::new("test".into(), serde_json::json!({}), Arc::new(store))
                .with_log_trace(LogTrace::from_static(capture)),
        );
        let mut first = HeaderMap::new();
        first.insert(
            "x-request-id",
            "00000000-0000-0000-0000-000000000001".parse().unwrap(),
        );
        let mut second = HeaderMap::new();
        second.insert(
            "x-request-id",
            "00000000-0000-0000-0000-000000000002".parse().unwrap(),
        );
        let (refresh, revoke) = tokio::join!(
            token_json(
                State(server.clone()),
                Query(HashMap::new()),
                first,
                Json(serde_json::json!({"grant_type": "refresh_token"}))
            ),
            revoke_json(State(server.clone()), second, Json(serde_json::json!({}))),
        );
        assert!(refresh.status().is_client_error());
        assert!(revoke.status().is_client_error());
        let rows = capture.0.lock().unwrap();
        let id = |last| Some(Identifier(*uuid::Uuid::from_u128(last).as_bytes()));
        let lifecycle: Vec<_> = rows
            .iter()
            .filter(|(code, _)| code == "product_os.oauth.token_lifecycle.rejected")
            .collect();
        assert_eq!(lifecycle.len(), 2);
        assert!(lifecycle
            .iter()
            .any(|(_, context)| context.request_id == id(1)));
        assert!(lifecycle
            .iter()
            .any(|(_, context)| context.request_id == id(2)));
        assert!(rows
            .iter()
            .all(|(_, context)| context.request_id == id(1) || context.request_id == id(2)));
    }

    #[tokio::test]
    async fn diagnostic_endpoint_actual_response_boundaries_keep_protocol_reasons() {
        let capture = Box::leak(Box::new(Capture::default()));
        let audit = Arc::new(Audit::default());
        let server = Arc::new(server(capture, audit.clone()));
        for reason in [
            "invalid_request",
            "invalid_client",
            "invalid_grant",
            "unauthorized_client",
            "unsupported_grant_type",
            "invalid_scope",
            "unsupported_response_type",
            "access_denied",
            "invalid_target",
            "temporarily_unavailable",
            "server_error",
        ] {
            let result = response(
                &server,
                "token",
                Err(crate::WebError::InternalError(Some(reason.into()))),
                &headers(),
            )
            .await;
            let status = crate::response::oauth_error_status(reason).unwrap();
            assert_eq!(result.status(), status);
            assert_last(
                capture,
                if status.is_server_error() {
                    "failed"
                } else {
                    "rejected"
                },
                reason,
                if status.is_server_error() {
                    EventLevel::Error
                } else {
                    EventLevel::Warn
                },
            );
        }
        response(
            &server,
            "token",
            Err(crate::WebError::InternalError(Some(
                "PRIVATE_ERROR_DETAIL".into(),
            ))),
            &headers(),
        )
        .await;
        assert_last(capture, "rejected", "internal_error", EventLevel::Warn);
        let mut denied = OAuthResponse::default();
        denied.redirect(url::Url::parse("https://private.example/PRIVATE_CALLBACK?error=access_denied&state=PRIVATE_STATE").unwrap()).unwrap();
        assert_eq!(
            response(&server, "authorize", Ok(denied), &headers())
                .await
                .status()
                .as_u16(),
            302
        );
        assert_last(
            capture,
            "rejected",
            "authorization_denied",
            EventLevel::Warn,
        );
        response(
            &server,
            "introspect",
            Ok(OAuthResponse::default().body(r#"{"active":false,"private":"PRIVATE_TOKEN"}"#)),
            &headers(),
        )
        .await;
        assert_last(capture, "rejected", "invalid_token", EventLevel::Warn);
        let mut bad_request = OAuthResponse::default();
        bad_request.client_error().unwrap();
        response(&server, "token", Ok(bad_request), &headers()).await;
        assert_last(capture, "rejected", "http_client_error", EventLevel::Warn);
        assert_eq!(
            audit.records.lock().unwrap().last().unwrap().outcome,
            SecurityDecisionOutcome::Denied
        );
        assert_eq!(
            jwks(State(server.clone()), headers())
                .await
                .status()
                .as_u16(),
            500
        );
        assert_last(capture, "failed", "internal_error", EventLevel::Error);
        assert!(capture
            .0
            .lock()
            .unwrap()
            .last()
            .unwrap()
            .2
            .contains(&("operation".into(), "jwks".into())));
        response(&server, "revoke", Ok(OAuthResponse::default()), &headers()).await;
        assert_last(capture, "completed", "response_prepared", EventLevel::Debug);
    }

    #[tokio::test]
    async fn diagnostic_endpoint_audit_failure_retains_prepared_outcome() {
        let capture = Box::leak(Box::new(Capture::default()));
        let audit = Arc::new(Audit {
            fail: true,
            ..Default::default()
        });
        let server = Arc::new(server(capture, audit));
        let result = response(
            &server,
            "token",
            Ok(OAuthResponse::default().body("PRIVATE_TOKEN_RESPONSE")),
            &headers(),
        )
        .await;
        assert_eq!(result.status().as_u16(), 503);
        assert_eq!(result.headers().get("cache-control").unwrap(), "no-store");
        assert_last(capture, "failed", "audit_record_failed", EventLevel::Error);
        {
            let rows = capture.0.lock().unwrap();
            let audit = &rows[rows.len() - 2];
            assert_eq!(audit.0, "product_os.oauth.audit.failed");
            assert!(audit.2.contains(&("operation".into(), "token".into())));
            assert!(audit
                .2
                .contains(&("decision_outcome".into(), "allowed".into())));
            let fields = &rows.last().unwrap().2;
            assert!(fields.contains(&("original_status".into(), "200".into())));
            assert!(fields.contains(&("original_reason".into(), "decision_allowed".into())));
            assert!(fields.contains(&("stage".into(), "security_audit".into())));
        }
        let mut rejected = OAuthResponse::default();
        rejected.client_error().unwrap();
        assert_eq!(
            response(&server, "token", Ok(rejected), &headers())
                .await
                .status()
                .as_u16(),
            503
        );
        {
            let rows = capture.0.lock().unwrap();
            let fields = &rows.last().unwrap().2;
            assert!(fields.contains(&("original_status".into(), "400".into())));
            assert!(fields.contains(&("original_reason".into(), "http_client_error".into())));
        }
        #[cfg(feature = "dcr")]
        {
            let result = dcr_register(
                State(server),
                headers(),
                Json(serde_json::json!({"PRIVATE_METADATA": "PRIVATE_VALUE"})),
            )
            .await;
            assert_eq!(result.status().as_u16(), 503);
            assert_last(capture, "failed", "audit_record_failed", EventLevel::Error);
            let rows = capture.0.lock().unwrap();
            let fields = &rows.last().unwrap().2;
            assert!(fields.contains(&("original_status".into(), "503".into())));
            assert!(fields.contains(&("original_reason".into(), "dcr_not_enabled".into())));
        }
    }
}
