//! Authentication module
//!
//! Provides authentication headers, error types, and key exchange mechanisms
//! for secure communication between Product OS nodes.

use std::prelude::v1::*;

use headers::{Header, HeaderName};

use once_cell::sync::Lazy;
use product_os_request::ProductOSClient;
use serde::{Deserialize, Serialize};

/// Error returned when command-control authentication fails.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandControlAuthenticateError {
    /// The specific error state.
    pub error: CommandControlAuthenticateErrorState,
}

/// Describes the kind of authentication error that occurred.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CommandControlAuthenticateErrorState {
    /// A key validation error with a descriptive message.
    KeyError(String),
    /// No error (used as a default/sentinel value).
    None,
}

impl std::error::Error for CommandControlAuthenticateError {}

impl std::fmt::Display for CommandControlAuthenticateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.error {
            CommandControlAuthenticateErrorState::KeyError(m) => write!(f, "{}", m),
            CommandControlAuthenticateErrorState::None => write!(f, "No error"),
        }
    }
}

static X_INTERACT_COMMAND: Lazy<HeaderName> =
    Lazy::new(|| HeaderName::from_static("x-product-os-command"));
static X_INTERACT_CONTROL: Lazy<HeaderName> =
    Lazy::new(|| HeaderName::from_static("x-product-os-control"));
static X_INTERACT_VERIFY: Lazy<HeaderName> =
    Lazy::new(|| HeaderName::from_static("x-product-os-verify"));

/// Custom header for the Product OS command identifier.
pub struct XProductOSCommandHeader(String);

impl XProductOSCommandHeader {
    /// Consumes the header and returns the inner value.
    pub fn value(self) -> String {
        self.0
    }
}

impl Header for XProductOSCommandHeader {
    fn name() -> &'static HeaderName {
        &X_INTERACT_COMMAND
    }

    fn decode<'i, I>(values: &mut I) -> Result<Self, headers::Error>
    where
        I: Iterator<Item = &'i headers::HeaderValue>,
    {
        let value = values.next().ok_or_else(headers::Error::invalid)?;

        Ok(XProductOSCommandHeader(value.to_str().unwrap().to_string()))
    }

    fn encode<E>(&self, values: &mut E)
    where
        E: Extend<headers::HeaderValue>,
    {
        let value = headers::HeaderValue::from_str(self.0.as_str()).unwrap();
        values.extend(std::iter::once(value));
    }
}

/// Custom header for the Product OS control identifier.
pub struct XProductOSControlHeader(String);

impl XProductOSControlHeader {
    /// Consumes the header and returns the inner value.
    pub fn value(self) -> String {
        self.0
    }
}

impl Header for XProductOSControlHeader {
    fn name() -> &'static HeaderName {
        &X_INTERACT_CONTROL
    }

    fn decode<'i, I>(values: &mut I) -> Result<Self, headers::Error>
    where
        I: Iterator<Item = &'i headers::HeaderValue>,
    {
        let value = values.next().ok_or_else(headers::Error::invalid)?;

        Ok(XProductOSControlHeader(value.to_str().unwrap().to_string()))
    }

    fn encode<E>(&self, values: &mut E)
    where
        E: Extend<headers::HeaderValue>,
    {
        let value = headers::HeaderValue::from_str(self.0.as_str()).unwrap();
        values.extend(std::iter::once(value));
    }
}

/// Custom header for the Product OS verification tag.
pub struct XProductOSVerifyHeader(String);

impl XProductOSVerifyHeader {
    /// Consumes the header and returns the inner value.
    pub fn value(self) -> String {
        self.0
    }
}

impl Header for XProductOSVerifyHeader {
    fn name() -> &'static HeaderName {
        &X_INTERACT_VERIFY
    }

    fn decode<'i, I>(values: &mut I) -> Result<Self, headers::Error>
    where
        I: Iterator<Item = &'i headers::HeaderValue>,
    {
        let value = values.next().ok_or_else(headers::Error::invalid)?;

        Ok(XProductOSVerifyHeader(value.to_str().unwrap().to_string()))
    }

    fn encode<E>(&self, values: &mut E)
    where
        E: Extend<headers::HeaderValue>,
    {
        let value = headers::HeaderValue::from_str(self.0.as_str()).unwrap();
        values.extend(std::iter::once(value));
    }
}

/// Versioned ML-KEM-768 key exchange message between nodes.
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthExchangeKeyData {
    /// Protocol version. Version 1 is ML-KEM-768 with ML-DSA-65-authenticated TLS.
    pub version: u8,
    /// Key encapsulation algorithm; only `ML-KEM-768` is accepted.
    pub algorithm: String,
    /// Identifier of the node sending this message.
    pub identifier: String,
    /// Initiator session identifier, echoed by the responder.
    pub session: String,
    /// Initiator's ML-KEM-768 encapsulation key, present in requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encapsulation_key: Option<Vec<u8>>,
    /// ML-KEM-768 ciphertext, present in responses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ciphertext: Option<Vec<u8>>,
}

/// Generates a self-trust key pair for the local node.
///
/// Creates an ML-KEM-768 secret for local self-trust. Also adds the
/// controller's own certificates as trusted.
pub fn perform_self_trust(controller: &mut crate::ProductOSController) {
    let started = std::time::Instant::now();
    let association = controller.registry.get_me().get_identifier().to_string();
    let (_, public_key) = match controller.create_key_session() {
        Ok(session) => session,
        Err(_) => {
            crate::events::emit_failed_with_duration(
                &controller.log_trace,
                "self_trust",
                "ml_kem_session_create_failed",
                None,
                started.elapsed(),
            );
            return;
        }
    };
    if controller
        .encapsulate_key(&public_key, association)
        .is_err()
    {
        crate::events::emit_failed_with_duration(
            &controller.log_trace,
            "self_trust",
            "ml_kem_encapsulation_failed",
            None,
            started.elapsed(),
        );
        return;
    }

    let certificates: Vec<Vec<u8>> = controller.certificates.certificates.to_vec();
    for cert in certificates {
        controller.requester.add_trusted_certificate_der(cert);
        controller.client.build(&controller.requester);
    }
    crate::events::emit_completed_with_duration(
        &controller.log_trace,
        "self_trust",
        started.elapsed(),
    );
}

/// Performs ML-KEM-768 key exchange with remote nodes that do not yet have a shared key.
pub async fn perform_key_exchange(controller: &mut crate::ProductOSController) {
    let self_identifier = controller.registry.get_me().get_identifier().to_string();
    #[allow(deprecated)]
    let control_url = controller.registry.get_me().get_address();
    let nodes = controller.registry.get_nodes_endpoints(0, true);
    let log_trace = controller.log_trace.clone();

    for (_identifier, (url, key)) in nodes {
        if url == control_url || key.is_some() {
            continue;
        }
        let started = std::time::Instant::now();

        let (key_session, encapsulation_key) = match controller.create_key_session() {
            Ok(session) => session,
            Err(_) => {
                crate::events::emit_failed_with_duration(
                    &log_trace,
                    "key_exchange",
                    "ml_kem_session_create_failed",
                    None,
                    started.elapsed(),
                );
                continue;
            }
        };
        let key_exchange = AuthExchangeKeyData {
            version: 1,
            algorithm: "ML-KEM-768".to_string(),
            identifier: self_identifier.clone(),
            session: key_session.clone(),
            encapsulation_key: Some(encapsulation_key),
            ciphertext: None,
        };
        let payload = match serde_json::value::to_value(key_exchange) {
            Ok(payload) => payload,
            Err(_) => {
                crate::events::emit_failed_with_duration(
                    &log_trace,
                    "key_exchange",
                    "request_encode_failed",
                    None,
                    started.elapsed(),
                );
                continue;
            }
        };

        match crate::commands::command_with_log_trace(
            &controller.client,
            url,
            vec![],
            "auth",
            "exchange",
            Some(payload),
            &log_trace,
        )
        .await
        {
            Ok(response) => match response.try_status() {
                Some(status) if status == product_os_request::StatusCode::OK => {
                    match crate::events::decode_response_with_duration::<AuthExchangeKeyData>(
                        &log_trace,
                        "key_exchange",
                        controller.client.text(response).await,
                        Some(started.elapsed()),
                    ) {
                        Some(exchange)
                            if exchange.version == 1
                                && exchange.algorithm == "ML-KEM-768"
                                && exchange.session == key_session
                                && exchange.ciphertext.is_some() =>
                        {
                            if let Some(ciphertext) = exchange.ciphertext {
                                match controller.decapsulate_key(
                                    key_session.as_str(),
                                    ciphertext.as_slice(),
                                    exchange.identifier,
                                ) {
                                    Ok(()) => crate::events::emit_completed_with_duration(
                                        &log_trace,
                                        "key_exchange",
                                        started.elapsed(),
                                    ),
                                    Err(_) => crate::events::emit_failed_with_duration(
                                        &log_trace,
                                        "key_exchange",
                                        "ml_kem_decapsulation_failed",
                                        None,
                                        started.elapsed(),
                                    ),
                                }
                            }
                        }
                        Some(_) => crate::events::emit_rejected_with_duration(
                            &log_trace,
                            "key_exchange",
                            "unsupported_key_exchange_protocol",
                            None,
                            started.elapsed(),
                        ),
                        None => {}
                    }
                }
                Some(status) if status == product_os_request::StatusCode::CONFLICT => {
                    crate::events::emit_rejected_with_duration(
                        &log_trace,
                        "key_exchange",
                        "remote_key_conflict",
                        Some(status.as_u16()),
                        started.elapsed(),
                    );
                }
                Some(status) => {
                    if status.as_u16() < 500 {
                        crate::events::emit_rejected_with_duration(
                            &log_trace,
                            "key_exchange",
                            "remote_status_unhealthy",
                            Some(status.as_u16()),
                            started.elapsed(),
                        );
                    } else {
                        crate::events::emit_failed_with_duration(
                            &log_trace,
                            "key_exchange",
                            "remote_status_unhealthy",
                            Some(status.as_u16()),
                            started.elapsed(),
                        );
                    }
                }
                None => crate::events::emit_failed_with_duration(
                    &log_trace,
                    "key_exchange",
                    "response_status_missing",
                    None,
                    started.elapsed(),
                ),
            },
            Err(error) => crate::events::emit_request_failed_with_duration(
                &log_trace,
                "key_exchange",
                &error,
                Some(started.elapsed()),
            ),
        }
    }
}
