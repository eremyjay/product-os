//! Command handlers for Product OS Server
//!
//! Provides HTTP endpoint handlers for command-and-control operations.

use std::prelude::v1::*;

use parking_lot::Mutex;
use std::sync::Arc;

use product_os_router::shared::{
    Body, Extension, HeaderMap, Json, Response, ResponseBuilder, StatusCode, TypedHeader,
};
use product_os_router::{Method, ProductOSRouter};

#[cfg(feature = "controller")]
use crate::request_context::{parse_request_identifier, parse_traceparent_identifier};
#[cfg(test)]
use product_os_log_trace::Identifier;
use product_os_log_trace::{EventContext, LogTrace};
use serde::{Deserialize, Serialize};

#[cfg(feature = "controller")]
use product_os_command_control::{
    authentication::AuthExchangeKeyData, authentication::XProductOSCommandHeader,
    authentication::XProductOSVerifyHeader, Node, ProductOSController,
};

use crate::CONTROLLER_LOCK_TIMEOUT;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusResponse {
    status: Status,
    address: String,
    process_id: u32,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Status {
    Ok,
    Error,
}

/// Helper function to build a response
fn build_response(status: StatusCode, body: String) -> Response {
    ResponseBuilder::new()
        .status(status)
        .header("content-type", "application/json")
        .body(Body::from(body))
        .unwrap_or_else(|_| {
            let mut resp = Response::new(Body::from("{}"));
            *resp.status_mut() = status;
            resp
        })
}

#[cfg(feature = "controller")]
fn emit_command_event(
    log_trace: &LogTrace,
    headers: &HeaderMap,
    operation: &'static str,
    status: StatusCode,
    reason: Option<&'static str>,
) {
    let request_id = headers
        .get("x-request-id")
        .and_then(|value| value.to_str().ok())
        .and_then(parse_request_identifier);
    let context = EventContext {
        request_id,
        trace_id: headers
            .get("traceparent")
            .and_then(|value| value.to_str().ok())
            .and_then(parse_traceparent_identifier),
        span_id: None,
        operation_id: None,
    };
    crate::events::emit_command_outcome(
        log_trace,
        context,
        operation,
        status.as_u16(),
        reason,
        Some(
            CONTROLLER_LOCK_TIMEOUT
                .as_millis()
                .min(u128::from(u64::MAX)) as u64,
        ),
    );
}

#[cfg(feature = "controller")]
fn command_success_response<T: Serialize>(
    log_trace: &LogTrace,
    headers: &HeaderMap,
    operation: &'static str,
    value: &T,
) -> Response {
    match serde_json::to_string(value) {
        Ok(body) => {
            emit_command_event(log_trace, headers, operation, StatusCode::OK, None);
            build_response(StatusCode::OK, body)
        }
        Err(_) => {
            emit_command_event(
                log_trace,
                headers,
                operation,
                StatusCode::INTERNAL_SERVER_ERROR,
                Some("response_serialization_failed"),
            );
            build_response(StatusCode::INTERNAL_SERVER_ERROR, "{}".to_string())
        }
    }
}

/// Helper function to handle controller lock with timeout
///
/// This helper acquires a lock on the controller with a timeout, executes the operation,
/// and serializes the result as a JSON response.
///
/// # Arguments
///
/// * `controller_mutex` - The controller mutex to lock
/// * `operation` - The operation to execute on the locked controller
#[cfg(feature = "controller")]
#[allow(dead_code)]
fn with_controller_lock<F, R>(
    controller_mutex: Arc<Mutex<ProductOSController>>,
    operation: F,
) -> Response
where
    F: FnOnce(&mut ProductOSController) -> R,
    R: Serialize,
{
    match controller_mutex.try_lock_for(CONTROLLER_LOCK_TIMEOUT) {
        None => build_response(StatusCode::GATEWAY_TIMEOUT, "{}".to_string()),
        Some(mut controller) => {
            let result = operation(&mut controller);
            let response_body = serde_json::to_string(&result).unwrap_or_else(|_| "{}".to_string());
            build_response(StatusCode::OK, response_body)
        }
    }
}

#[cfg(feature = "controller")]
pub fn command_responder<S>(router: &mut ProductOSRouter<S>)
where
    S: Clone + Send + Sync + 'static,
{
    router.add_handler("/command/auth/exchange", Method::POST, exchange_handler);

    router.add_handler("/command/status/alive", Method::POST, status_alive);
    router.add_handler("/command/status/ping", Method::POST, check_handler);
    router.add_handler("/command/status/announce", Method::POST, announce_handler);
}

#[cfg(feature = "controller")]
async fn exchange_handler(
    Extension(controller_mutex): Extension<Arc<Mutex<ProductOSController>>>,
    Extension(log_trace): Extension<LogTrace>,
    headers: HeaderMap,
    Json(payload): Json<AuthExchangeKeyData>,
) -> Response {
    match controller_mutex.try_lock_for(CONTROLLER_LOCK_TIMEOUT) {
        None => {
            emit_command_event(
                &log_trace,
                &headers,
                "auth_exchange",
                StatusCode::GATEWAY_TIMEOUT,
                Some("controller_busy"),
            );
            build_response(StatusCode::GATEWAY_TIMEOUT, "{}".to_string())
        }
        Some(mut controller) => {
            if payload.version != 1
                || payload.algorithm != "ML-KEM-768"
                || payload.identifier.trim().is_empty()
                || payload.session.trim().is_empty()
                || payload
                    .encapsulation_key
                    .as_ref()
                    .map_or(true, Vec::is_empty)
                || payload.ciphertext.is_some()
            {
                emit_command_event(
                    &log_trace,
                    &headers,
                    "auth_exchange",
                    StatusCode::BAD_REQUEST,
                    Some("invalid_key_exchange_message"),
                );
                return build_response(StatusCode::BAD_REQUEST, "{}".to_string());
            }

            let remote_identifier = payload.identifier;
            let remote_session = payload.session;
            let remote_encapsulation_key = payload.encapsulation_key.unwrap_or_default();

            match controller.get_key(remote_identifier.as_str()) {
                None => match controller.encapsulate_key(
                    remote_encapsulation_key.as_slice(),
                    remote_identifier.clone(),
                ) {
                    Ok(ciphertext) => {
                        let response = AuthExchangeKeyData {
                            version: 1,
                            algorithm: "ML-KEM-768".to_string(),
                            identifier: controller.get_registry().get_me().get_identifier(),
                            session: remote_session,
                            encapsulation_key: None,
                            ciphertext: Some(ciphertext),
                        };
                        command_success_response(&log_trace, &headers, "auth_exchange", &response)
                    }
                    Err(_) => {
                        emit_command_event(
                            &log_trace,
                            &headers,
                            "auth_exchange",
                            StatusCode::INTERNAL_SERVER_ERROR,
                            Some("ml_kem_encapsulation_failed"),
                        );
                        build_response(StatusCode::INTERNAL_SERVER_ERROR, "{}".to_string())
                    }
                },
                Some(_) => {
                    emit_command_event(
                        &log_trace,
                        &headers,
                        "auth_exchange",
                        StatusCode::CONFLICT,
                        Some("identifier_conflict"),
                    );
                    build_response(StatusCode::CONFLICT, "{}".to_string())
                }
            }
        }
    }
}

#[cfg(feature = "controller")]
async fn status_alive(
    TypedHeader(x_product_os_command): TypedHeader<XProductOSCommandHeader>,
    TypedHeader(x_product_os_verify): TypedHeader<XProductOSVerifyHeader>,
    Extension(controller_mutex): Extension<Arc<Mutex<ProductOSController>>>,
    Extension(log_trace): Extension<LogTrace>,
    headers: HeaderMap,
) -> Response {
    match controller_mutex.try_lock_for(CONTROLLER_LOCK_TIMEOUT) {
        None => {
            emit_command_event(
                &log_trace,
                &headers,
                "status_alive",
                StatusCode::GATEWAY_TIMEOUT,
                Some("controller_busy"),
            );
            build_response(StatusCode::GATEWAY_TIMEOUT, "{}".to_string())
        }
        Some(controller) => {
            match controller.authenticate_command_control::<&Node>(
                None,
                None,
                None,
                Some(x_product_os_command.value().as_str()),
                Some(x_product_os_verify.value().as_str()),
            ) {
                Ok(_) => {
                    emit_command_event(&log_trace, &headers, "status_alive", StatusCode::OK, None);
                    build_response(StatusCode::OK, "{ \"status\": \"ok\" }".to_string())
                }
                Err(e) => {
                    emit_command_event(
                        &log_trace,
                        &headers,
                        "status_alive",
                        StatusCode::UNAUTHORIZED,
                        Some("authentication_denied"),
                    );
                    build_response(
                        StatusCode::UNAUTHORIZED,
                        serde_json::to_string(&e).unwrap_or_else(|_| "{}".to_string()),
                    )
                }
            }
        }
    }
}

#[cfg(feature = "controller")]
async fn check_handler(
    TypedHeader(x_product_os_command): TypedHeader<XProductOSCommandHeader>,
    TypedHeader(x_product_os_verify): TypedHeader<XProductOSVerifyHeader>,
    Extension(controller_mutex): Extension<Arc<Mutex<ProductOSController>>>,
    Extension(log_trace): Extension<LogTrace>,
    headers: HeaderMap,
) -> Response {
    match controller_mutex.try_lock_for(CONTROLLER_LOCK_TIMEOUT) {
        None => {
            emit_command_event(
                &log_trace,
                &headers,
                "status_ping",
                StatusCode::GATEWAY_TIMEOUT,
                Some("controller_busy"),
            );
            build_response(StatusCode::GATEWAY_TIMEOUT, "{}".to_string())
        }
        Some(controller) => {
            match controller.authenticate_command_control::<&Node>(
                None,
                None,
                None,
                Some(x_product_os_command.value().as_str()),
                Some(x_product_os_verify.value().as_str()),
            ) {
                Ok(_) => {
                    let response = StatusResponse {
                        status: Status::Ok,
                        address: controller
                            .get_registry()
                            .get_me()
                            .try_get_address()
                            .map(|a| a.to_string())
                            .unwrap_or_default(),
                        process_id: controller.get_registry().get_me().get_process_id(),
                    };
                    command_success_response(&log_trace, &headers, "status_ping", &response)
                }
                Err(e) => {
                    emit_command_event(
                        &log_trace,
                        &headers,
                        "status_ping",
                        StatusCode::UNAUTHORIZED,
                        Some("authentication_denied"),
                    );
                    build_response(
                        StatusCode::UNAUTHORIZED,
                        serde_json::to_string(&e).unwrap_or_else(|_| "{}".to_string()),
                    )
                }
            }
        }
    }
}

#[cfg(feature = "controller")]
async fn announce_handler(
    TypedHeader(x_product_os_command): TypedHeader<XProductOSCommandHeader>,
    TypedHeader(x_product_os_verify): TypedHeader<XProductOSVerifyHeader>,
    Extension(controller_mutex): Extension<Arc<Mutex<ProductOSController>>>,
    Extension(log_trace): Extension<LogTrace>,
    headers: HeaderMap,
    Json(payload): Json<product_os_command_control::Node>,
) -> Response {
    match controller_mutex.try_lock_for(CONTROLLER_LOCK_TIMEOUT) {
        None => {
            emit_command_event(
                &log_trace,
                &headers,
                "status_announce",
                StatusCode::GATEWAY_TIMEOUT,
                Some("controller_busy"),
            );
            build_response(StatusCode::GATEWAY_TIMEOUT, "{}".to_string())
        }
        Some(mut controller) => {
            match controller.authenticate_command_control::<&Node>(
                None,
                Some(&payload),
                None,
                Some(x_product_os_command.value().as_str()),
                Some(x_product_os_verify.value().as_str()),
            ) {
                Ok(_) => {
                    let identifier = payload.get_identifier();
                    let node = payload;
                    controller.upsert_node_local(identifier, node);

                    let response = StatusResponse {
                        status: Status::Ok,
                        address: controller
                            .get_registry()
                            .get_me()
                            .try_get_address()
                            .map(|a| a.to_string())
                            .unwrap_or_default(),
                        process_id: controller.get_registry().get_me().get_process_id(),
                    };
                    command_success_response(&log_trace, &headers, "status_announce", &response)
                }
                Err(e) => {
                    emit_command_event(
                        &log_trace,
                        &headers,
                        "status_announce",
                        StatusCode::UNAUTHORIZED,
                        Some("authentication_denied"),
                    );
                    build_response(
                        StatusCode::UNAUTHORIZED,
                        serde_json::to_string(&e).unwrap_or_else(|_| "{}".to_string()),
                    )
                }
            }
        }
    }
}

#[cfg(test)]
mod diagnostic_tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
    struct Capture(std::sync::Mutex<Vec<String>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            assert_eq!(event.context.request_id, Some(Identifier([0x11; 16])));
            assert_eq!(event.context.trace_id, Some(Identifier([0x22; 16])));
            for field in event.fields {
                if let FieldValue::Explanation(text) = field.value {
                    assert!(!text.as_str().contains("PRIVATE"));
                }
                if field.key == "reason" {
                    if let FieldValue::Code(reason) = field.value {
                        self.0.lock().unwrap().push(reason.into());
                    }
                }
            }
            Ok(())
        }
    }

    #[test]
    fn correlation_parsers_reject_malformed_or_zero_trace_context() {
        assert_eq!(
            parse_request_identifier("11111111111111111111111111111111"),
            Some(Identifier([0x11; 16]))
        );
        assert!(parse_request_identifier("11111111-1111111-11111-11111111111111").is_none());
        assert!(parse_request_identifier("private request id").is_none());
        assert_eq!(
            parse_traceparent_identifier("00-22222222222222222222222222222222-3333333333333333-01"),
            Some(Identifier([0x22; 16])),
        );
        for invalid in [
            "00-00000000000000000000000000000000-3333333333333333-01",
            "00-22222222222222222222222222222222-0000000000000000-01",
            "00-2222222222222222222222222222222G-3333333333333333-01",
            "00-22222222222222222222222222222222-3333333333333333-01-extra",
            "ff-22222222222222222222222222222222-3333333333333333-01",
        ] {
            assert!(parse_traceparent_identifier(invalid).is_none());
        }
    }

    #[tokio::test]
    async fn response_serialization_failure_reports_unconfirmed_effects() {
        struct FailingResponse;
        impl Serialize for FailingResponse {
            fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
                Err(serde::ser::Error::custom("PRIVATE serialization details"))
            }
        }
        static CAPTURE: Capture = Capture(std::sync::Mutex::new(Vec::new()));
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-request-id",
            "11111111-1111-1111-1111-111111111111".parse().unwrap(),
        );
        headers.insert(
            "traceparent",
            "00-22222222222222222222222222222222-3333333333333333-01"
                .parse()
                .unwrap(),
        );
        let response = command_success_response(
            &LogTrace::from_static(&CAPTURE),
            &headers,
            "status_announce",
            &FailingResponse,
        );
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        use product_os_http_body::BodyExt;
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(&body[..], b"{}");
        assert_eq!(
            *CAPTURE.0.lock().unwrap(),
            vec!["response_serialization_failed"]
        );
    }
    #[tokio::test]
    async fn diagnostic_command_actual_exchange_rejection_and_encapsulation_failure() {
        static CAPTURE: Capture = Capture(std::sync::Mutex::new(Vec::new()));
        let certificates = product_os_security::certificates::Certificates::new_self_signed(
            vec![("CN".into(), "localhost".into())],
            Some(vec!["localhost".into()]),
            None,
            None,
            None,
            Some(product_os_security::certificates::CertificatesFormat::Pem),
        );
        let controller = Arc::new(Mutex::new(ProductOSController::new(
            product_os_command_control::CommandControl::default(),
            certificates,
            None,
            None,
        )));
        for (version, expected) in [
            (0, StatusCode::BAD_REQUEST),
            (1, StatusCode::INTERNAL_SERVER_ERROR),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(
                "x-request-id",
                "11111111-1111-1111-1111-111111111111".parse().unwrap(),
            );
            headers.insert(
                "traceparent",
                "00-22222222222222222222222222222222-3333333333333333-01"
                    .parse()
                    .unwrap(),
            );
            let response = exchange_handler(
                Extension(controller.clone()),
                Extension(LogTrace::from_static(&CAPTURE)),
                headers,
                Json(AuthExchangeKeyData {
                    version,
                    algorithm: "ML-KEM-768".into(),
                    identifier: "PRIVATE association".into(),
                    session: "PRIVATE session".into(),
                    encapsulation_key: Some(vec![1]),
                    ciphertext: None,
                }),
            )
            .await;
            assert_eq!(response.status(), expected);
            assert!(controller.lock().get_key("PRIVATE association").is_none());
        }
        assert_eq!(
            *CAPTURE.0.lock().unwrap(),
            vec![
                "invalid_key_exchange_message",
                "ml_kem_encapsulation_failed"
            ]
        );
    }

    #[tokio::test]
    async fn command_routes_register_and_reject_incomplete_requests() {
        use product_os_router::shared::{Body, RequestBuilder};
        use product_os_router::{ProductOSRouter, ServiceExt};

        let certificates = product_os_security::certificates::Certificates::new_self_signed(
            vec![("CN".into(), "localhost".into())],
            Some(vec!["localhost".into()]),
            None,
            None,
            None,
            Some(product_os_security::certificates::CertificatesFormat::Pem),
        );
        let controller = Arc::new(Mutex::new(ProductOSController::new(
            product_os_command_control::CommandControl::default(),
            certificates,
            None,
            None,
        )));
        let mut router = ProductOSRouter::new();
        router.add_extension(controller);
        router.add_extension(LogTrace::noop());
        command_responder(&mut router);
        let service = router.into_service();

        for (path, expected) in [
            ("/command/auth/exchange", StatusCode::UNSUPPORTED_MEDIA_TYPE),
            ("/command/status/alive", StatusCode::BAD_REQUEST),
            ("/command/status/ping", StatusCode::BAD_REQUEST),
            ("/command/status/announce", StatusCode::BAD_REQUEST),
        ] {
            let response = service
                .clone()
                .oneshot(
                    RequestBuilder::new()
                        .method("POST")
                        .uri(path)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.status(),
                expected,
                "incomplete command request should reject at {path}"
            );
        }
    }
}
