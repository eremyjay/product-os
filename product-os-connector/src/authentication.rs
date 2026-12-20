use std::prelude::v1::*;

use chrono::TimeZone;
use product_os_log_trace::LogTrace;
use product_os_request::{Method, ProductOSClient};
use product_os_utilities::data::{Data, DataFormat, Mapping};
use product_os_utilities::ProductOSError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::str::FromStr;

use crate::ConnectorKind;

#[derive(Clone, Debug, Deserialize, Serialize, Eq, Hash, PartialEq, Ord, PartialOrd)]
#[serde(rename_all = "lowercase")]
#[allow(clippy::upper_case_acronyms)]
pub enum AuthenticationKind {
    OAuth2,
    JWT,
    Key,
    UserPass,
    IPAddr,
    None,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Authentication {
    pub methods: BTreeMap<AuthenticationKind, AuthenticationMethod>,
}

impl Authentication {
    pub fn new() -> Self {
        Self {
            methods: BTreeMap::new(),
        }
    }

    pub fn get(&self, kind: &AuthenticationKind) -> Option<AuthenticationMethod> {
        if self.methods.is_empty() {
            Some(AuthenticationMethod {
                connector_kind: ConnectorKind::Rest,
                data_format: DataFormat::Map,
                name: "none".to_string(),
                enabled: true,
                kind: AuthenticationKind::None,
                authentication_values: BTreeMap::default(),
            })
        } else {
            self.methods.get(kind).map(std::borrow::ToOwned::to_owned)
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthenticationValue {
    pub value: Value,
    pub header_name: Option<String>,
    pub body_name: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthenticationMethod {
    pub connector_kind: ConnectorKind,
    pub data_format: DataFormat,
    pub name: String,
    pub enabled: bool,
    pub kind: AuthenticationKind,
    pub authentication_values: BTreeMap<String, AuthenticationValue>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct AuthenticationToken {
    pub token: String,
    pub expires: Option<String>,
}

impl AuthenticationMethod {
    fn event_method(&self) -> &'static str {
        match self.kind {
            AuthenticationKind::OAuth2 => "oauth2",
            AuthenticationKind::JWT => "jwt",
            AuthenticationKind::Key => "key",
            AuthenticationKind::UserPass => "user_pass",
            AuthenticationKind::IPAddr => "ip_addr",
            AuthenticationKind::None => "none",
        }
    }

    #[allow(clippy::too_many_lines)]
    pub async fn lock<'a>(&self, payload: &'a Mapping) -> &'a Mapping {
        self.lock_with_log_trace(payload, &LogTrace::noop()).await
    }

    /// Applies outbound authentication and sends safe failure categories to
    /// the explicitly injected consumer hook.
    #[allow(clippy::too_many_lines)]
    pub async fn lock_with_log_trace<'a>(
        &self,
        payload: &'a Mapping,
        log_trace: &LogTrace,
    ) -> &'a Mapping {
        if self.enabled {
            match self.kind {
                AuthenticationKind::OAuth2 => {
                    let token_id = match self.authentication_values.get("token_id") {
                        Some(value) => value.to_owned(),
                        None => AuthenticationValue {
                            value: Value::String("Authorization".to_string()),
                            header_name: Some("Authorization".to_string()),
                            body_name: Some("Authorization".to_string()),
                        },
                    };

                    let token = match self.authentication_values.get("token") {
                        None => {
                            crate::events::emit_authentication_operation(
                                log_trace,
                                self.event_method(),
                                "token_load",
                                "failed",
                                "token_missing",
                            );
                            String::new()
                        }
                        Some(token) => {
                            if let Value::String(s) = &token.value {
                                let ensure_valid =
                                    match self.authentication_values.get("ensure_value") {
                                        None => false,
                                        Some(valid) => match &valid.value {
                                            Value::Bool(b) => b.to_owned(),
                                            Value::String(s) => matches!(s.as_str(), "true"),
                                            _ => false,
                                        },
                                    };

                                if ensure_valid {
                                    match self.ensure_valid_token(None).await {
                                        Ok(t) => t.token,
                                        Err(_) => {
                                            crate::events::emit_authentication_operation(
                                                log_trace,
                                                self.event_method(),
                                                "token_refresh",
                                                "failed",
                                                "token_refresh_failed",
                                            );
                                            String::new()
                                        }
                                    }
                                } else {
                                    s.to_owned()
                                }
                            } else {
                                crate::events::emit_authentication_operation(
                                    log_trace,
                                    self.event_method(),
                                    "token_load",
                                    "failed",
                                    "token_invalid_type",
                                );
                                String::new()
                            }
                        }
                    };

                    if payload.has_property("headers") {
                        let mut header_property = String::from("headers.");

                        match &token_id.header_name {
                            None => header_property.push_str("Authorization"),
                            Some(token_header_id) => {
                                header_property.push_str(token_header_id.as_str());

                                match payload.set_property(
                                    header_property.as_str(),
                                    Data::Text(token.clone()),
                                ) {
                                    Ok(_) => {}
                                    Err(_) => crate::events::emit_authentication_operation(
                                        log_trace,
                                        self.event_method(),
                                        "header_injection",
                                        "failed",
                                        "payload_mapping_failed",
                                    ),
                                }
                            }
                        }
                    }

                    if payload.has_property("body") {
                        let mut body_property = String::from("body.");

                        match &token_id.body_name {
                            None => body_property.push_str("Authorization"),
                            Some(token_body_id) => {
                                body_property.push_str(token_body_id.as_str());

                                match payload
                                    .set_property(body_property.as_str(), Data::Text(token.clone()))
                                {
                                    Ok(_) => {}
                                    Err(_) => crate::events::emit_authentication_operation(
                                        log_trace,
                                        self.event_method(),
                                        "body_injection",
                                        "failed",
                                        "payload_mapping_failed",
                                    ),
                                }
                            }
                        }
                    }
                }
                AuthenticationKind::JWT => {
                    let token_id = match self.authentication_values.get("token_id") {
                        Some(value) => value.to_owned(),
                        None => AuthenticationValue {
                            value: Value::String("Authorization".to_string()),
                            header_name: Some("Authorization".to_string()),
                            body_name: Some("Authorization".to_string()),
                        },
                    };

                    let secret = match payload.get_property(String::from("secret"), Data::Invalid) {
                        Data::Text(s) => Some(s.into_bytes()),
                        _ => match self.authentication_values.get("secret") {
                            None => None,
                            Some(secret) => match &secret.value {
                                Value::String(s) => Some(s.to_owned().into_bytes()),
                                _ => None,
                            },
                        },
                    };

                    let binary_data = match payload.get() {
                        Ok(data) => data.to_binary(),
                        Err(_) => vec![],
                    };

                    let secret_value = match &secret {
                        None => vec![],
                        Some(s) => s.to_owned(),
                    };

                    let mut jwt_generator = product_os_security::JWTGenerator::new(
                        None,
                        None,
                        String::new(),
                        2_630_000,
                        String::new(),
                        255,
                    );
                    let jwt = match jwt_generator.jwt_auth(
                        String::from_utf8_lossy(binary_data.as_slice()).to_string(),
                        None,
                        None,
                        None::<product_os_security::EmptyClaims>,
                        None,
                        secret_value.as_slice(),
                        None,
                        None,
                    ) {
                        Ok(jwt) => jwt,
                        Err(_e) => {
                            crate::events::emit_authentication_operation(
                                log_trace,
                                self.event_method(),
                                "jwt_generation",
                                "failed",
                                "credential_generation_failed",
                            );
                            (String::new(), String::new())
                        }
                    };

                    /*
                    let jwt = match String::from_utf8(product_os_security::create_auth(binary_data.as_slice(), Some(secret.as_slice()), None)) {
                        Ok(string) => string,
                        Err(_) => String::new()
                    };
                    */

                    if payload.has_property("headers") {
                        let mut header_property = String::from("headers.");

                        match &token_id.header_name {
                            None => {}
                            Some(token_header_id) => {
                                header_property.push_str(token_header_id.as_str());

                                match payload.set_property(
                                    header_property.as_str(),
                                    Data::Text(jwt.0.clone()),
                                ) {
                                    Ok(_) => {}
                                    Err(_) => crate::events::emit_authentication_operation(
                                        log_trace,
                                        self.event_method(),
                                        "header_injection",
                                        "failed",
                                        "payload_mapping_failed",
                                    ),
                                }
                            }
                        }

                        if secret.is_some() {
                            let mut header_property = String::from("headers.");
                            header_property.push_str("jwt_salt");

                            match payload
                                .set_property(header_property.as_str(), Data::Text(jwt.1.clone()))
                            {
                                Ok(_) => {}
                                Err(_) => crate::events::emit_authentication_operation(
                                    log_trace,
                                    self.event_method(),
                                    "header_injection",
                                    "failed",
                                    "payload_mapping_failed",
                                ),
                            }
                        }
                    }

                    if payload.has_property("body") {
                        let mut body_property = String::from("body.");

                        match &token_id.body_name {
                            None => {}
                            Some(token_body_id) => {
                                body_property.push_str(token_body_id.as_str());

                                match payload
                                    .set_property(body_property.as_str(), Data::Text(jwt.0.clone()))
                                {
                                    Ok(_) => {}
                                    Err(_) => crate::events::emit_authentication_operation(
                                        log_trace,
                                        self.event_method(),
                                        "body_injection",
                                        "failed",
                                        "payload_mapping_failed",
                                    ),
                                }
                            }
                        }

                        if secret.is_none() {
                        } else {
                            let mut body_property = String::from("body.");
                            body_property.push_str("jwt_salt");

                            match payload
                                .set_property(body_property.as_str(), Data::Text(jwt.1.clone()))
                            {
                                Ok(_) => {}
                                Err(_) => crate::events::emit_authentication_operation(
                                    log_trace,
                                    self.event_method(),
                                    "body_injection",
                                    "failed",
                                    "payload_mapping_failed",
                                ),
                            }
                        }
                    }
                }
                AuthenticationKind::Key => {
                    let key_id = match self.authentication_values.get("key_id") {
                        Some(value) => value.to_owned(),
                        None => AuthenticationValue {
                            value: Value::String("Authorization".to_string()),
                            header_name: Some("Authorization".to_string()),
                            body_name: Some("Authorization".to_string()),
                        },
                    };

                    let key = match payload.get_property(String::from("key"), Data::Invalid) {
                        Data::Text(s) => s,
                        _ => match self.authentication_values.get("key") {
                            None => String::new(),
                            Some(key) => match &key.value {
                                Value::String(s) => s.to_owned(),
                                _ => String::new(),
                            },
                        },
                    };

                    if payload.has_property("headers") {
                        let mut header_property = String::from("headers.");

                        match &key_id.header_name {
                            None => {}
                            Some(key_header_id) => {
                                header_property.push_str(key_header_id.as_str());

                                match payload
                                    .set_property(header_property.as_str(), Data::Text(key.clone()))
                                {
                                    Ok(_) => {}
                                    Err(_) => crate::events::emit_authentication_operation(
                                        log_trace,
                                        self.event_method(),
                                        "header_injection",
                                        "failed",
                                        "payload_mapping_failed",
                                    ),
                                }
                            }
                        }
                    }

                    if payload.has_property("body") {
                        let mut body_property = String::from("body.");

                        match &key_id.body_name {
                            None => {}
                            Some(key_body_id) => {
                                body_property.push_str(key_body_id.as_str());

                                match payload
                                    .set_property(body_property.as_str(), Data::Text(key.clone()))
                                {
                                    Ok(_) => {}
                                    Err(_) => crate::events::emit_authentication_operation(
                                        log_trace,
                                        self.event_method(),
                                        "body_injection",
                                        "failed",
                                        "payload_mapping_failed",
                                    ),
                                }
                            }
                        }
                    }
                }
                AuthenticationKind::UserPass => {
                    let client_id = match self.authentication_values.get("client_id") {
                        Some(value) => value.to_owned(),
                        None => AuthenticationValue {
                            value: Value::String("Authorization".to_string()),
                            header_name: Some("Authorization".to_string()),
                            body_name: Some("Authorization".to_string()),
                        },
                    };

                    let secret_id = match self.authentication_values.get("secret_id") {
                        Some(value) => value.to_owned(),
                        None => AuthenticationValue {
                            value: Value::String("Authorization".to_string()),
                            header_name: Some("Authorization".to_string()),
                            body_name: Some("Authorization".to_string()),
                        },
                    };

                    let client = match payload.get_property(String::from("client"), Data::Invalid) {
                        Data::Text(s) => s,
                        _ => match self.authentication_values.get("client") {
                            None => String::new(),
                            Some(client) => match &client.value {
                                Value::String(s) => s.to_owned(),
                                _ => String::new(),
                            },
                        },
                    };

                    let secret = match payload.get_property(String::from("secret"), Data::Invalid) {
                        Data::Text(s) => s,
                        _ => match self.authentication_values.get("secret") {
                            None => String::new(),
                            Some(secret) => match &secret.value {
                                Value::String(s) => s.to_owned(),
                                _ => String::new(),
                            },
                        },
                    };

                    if payload.has_property("headers") {
                        let mut header_property = String::from("headers.");

                        match &client_id.header_name {
                            None => {}
                            Some(key_header_id) => {
                                header_property.push_str(key_header_id.as_str());

                                match self.authentication_values.get("seperator") {
                                    None => {
                                        let mut key = client.clone();
                                        key.push_str(secret.as_str());

                                        match payload.set_property(
                                            header_property.as_str(),
                                            Data::Text(key.clone()),
                                        ) {
                                            Ok(_) => {}
                                            Err(_) => crate::events::emit_authentication_operation(
                                                log_trace,
                                                self.event_method(),
                                                "header_injection",
                                                "failed",
                                                "payload_mapping_failed",
                                            ),
                                        }
                                    }
                                    Some(separator_value) => {
                                        let separator = match &separator_value.value {
                                            Value::String(s) => s.to_owned(),
                                            _ => String::from(":"),
                                        };

                                        let mut key = client.clone();
                                        key.push_str(separator.as_str());
                                        key.push_str(secret.as_str());

                                        match payload.set_property(
                                            header_property.as_str(),
                                            Data::Text(key.clone()),
                                        ) {
                                            Ok(_) => {}
                                            Err(_) => crate::events::emit_authentication_operation(
                                                log_trace,
                                                self.event_method(),
                                                "header_injection",
                                                "failed",
                                                "payload_mapping_failed",
                                            ),
                                        }
                                    }
                                }
                            }
                        }
                    }

                    if payload.has_property("body") {
                        let mut body_property = String::from("body.");

                        match &client_id.body_name {
                            None => {}
                            Some(client_body_id) => {
                                body_property.push_str(client_body_id.as_str());

                                match payload.set_property(
                                    body_property.as_str(),
                                    Data::Text(client.clone()),
                                ) {
                                    Ok(_) => {}
                                    Err(_) => crate::events::emit_authentication_operation(
                                        log_trace,
                                        self.event_method(),
                                        "body_injection",
                                        "failed",
                                        "payload_mapping_failed",
                                    ),
                                }
                            }
                        }
                    }

                    if payload.has_property("body") {
                        let mut body_property = String::from("body.");

                        match &secret_id.body_name {
                            None => {}
                            Some(secret_body_id) => {
                                body_property.push_str(secret_body_id.as_str());

                                match payload.set_property(
                                    body_property.as_str(),
                                    Data::Text(secret.clone()),
                                ) {
                                    Ok(_) => {}
                                    Err(_) => crate::events::emit_authentication_operation(
                                        log_trace,
                                        self.event_method(),
                                        "body_injection",
                                        "failed",
                                        "payload_mapping_failed",
                                    ),
                                }
                            }
                        }
                    }
                }
                AuthenticationKind::IPAddr | AuthenticationKind::None => {}
            }
        }

        if !payload.has_property("headers") {
            let _ =
                payload.set_property("headers", Data::JSON(Value::Object(serde_json::Map::new())));
        }

        if !payload.has_property("body") {
            let _ = payload.set_property("body", Data::JSON(Value::Object(serde_json::Map::new())));
        }

        payload
    }

    pub async fn unlock<'a>(&self, payload: &'a Mapping) -> Result<&'a Mapping, ProductOSError> {
        self.unlock_with_log_trace(payload, &LogTrace::noop()).await
    }

    /// Validates inbound credentials and reports a bounded result category to
    /// the explicitly injected consumer hook.
    pub async fn unlock_with_log_trace<'a>(
        &self,
        payload: &'a Mapping,
        log_trace: &LogTrace,
    ) -> Result<&'a Mapping, ProductOSError> {
        if !self.enabled {
            crate::events::emit_authentication_operation(
                log_trace,
                self.event_method(),
                "unsupported_validation",
                "failed",
                "authentication_disabled",
            );
            return Err(ProductOSError::GenericError(String::from("Not enabled")));
        }

        let (operation, result) = match self.kind {
            AuthenticationKind::OAuth2 => {
                ("oauth_validation", self.oauth_token_auth(payload).await)
            }
            AuthenticationKind::JWT => ("jwt_validation", self.jwt_bearer_auth(payload).await),
            AuthenticationKind::Key => ("key_validation", self.header_auth(payload).await),
            AuthenticationKind::UserPass => (
                "user_pass_validation",
                self.client_password_auth(payload).await,
            ),
            AuthenticationKind::IPAddr => (
                "unsupported_validation",
                Err(ProductOSError::GenericError(String::from(
                    "Invalid auth type",
                ))),
            ),
            AuthenticationKind::None => return Ok(payload),
        };

        match &result {
            Ok(_) => crate::events::emit_authentication_operation(
                log_trace,
                self.event_method(),
                operation,
                "accepted",
                "valid_credential",
            ),
            Err(_) => crate::events::emit_authentication_operation(
                log_trace,
                self.event_method(),
                operation,
                "failed",
                if operation == "unsupported_validation" {
                    "unsupported_auth_method"
                } else {
                    "validation_failed"
                },
            ),
        }
        result
    }

    #[allow(clippy::unused_async)]
    pub async fn header_auth<'a>(
        &self,
        payload: &'a Mapping,
    ) -> Result<&'a Mapping, ProductOSError> {
        let header_identifier = match match self.authentication_values.get("auth_id") {
            Some(value) => value.to_owned(),
            None => AuthenticationValue {
                value: Value::String("Authorization".to_string()),
                header_name: Some("Authorization".to_string()),
                body_name: Some("Authorization".to_string()),
            },
        }
        .header_name
        {
            None => "Authorization".to_string(),
            Some(header_name) => header_name,
        };

        let header_key = match match self.authentication_values.get("header_key") {
            Some(value) => value.to_owned(),
            None => AuthenticationValue {
                value: Value::String("Authorization".to_string()),
                header_name: Some("Authorization".to_string()),
                body_name: Some("Authorization".to_string()),
            },
        }
        .value
        {
            Value::String(s) => s,
            _ => product_os_random::random_alphanumeric(10),
        };

        if payload.has_property("headers") {
            let mut header_id = String::from("headers.");
            header_id.push_str(header_identifier.as_str());

            let key = payload.get_property(header_id, Data::Text(String::new()));

            if key == Data::Text(header_key) {
                Ok(payload)
            } else {
                Err(ProductOSError::GenericError(String::from(
                    "Header key does not match",
                )))
            }
        } else {
            Err(ProductOSError::GenericError(String::from("Header missing")))
        }
    }

    #[allow(clippy::unused_async)]
    pub async fn jwt_bearer_auth<'a>(
        &self,
        payload: &'a Mapping,
    ) -> Result<&'a Mapping, ProductOSError> {
        let bearer_identifier = match match self.authentication_values.get("bearer_id") {
            Some(value) => value.to_owned(),
            None => AuthenticationValue {
                value: Value::String("Authorization".to_string()),
                header_name: Some("Authorization".to_string()),
                body_name: Some("Authorization".to_string()),
            },
        }
        .header_name
        {
            None => "Authorization".to_string(),
            Some(header_name) => header_name,
        };

        let secret = match match self.authentication_values.get("secret") {
            Some(value) => value.to_owned(),
            None => AuthenticationValue {
                value: Value::String("Authorization".to_string()),
                header_name: Some("Authorization".to_string()),
                body_name: Some("Authorization".to_string()),
            },
        }
        .value
        {
            Value::String(s) => s,
            _ => product_os_random::random_alphanumeric(10),
        };

        if payload.has_property("headers") {
            let mut bearer_id = String::from("headers.");
            bearer_id.push_str(bearer_identifier.as_str());

            let bearer = payload.get_property(bearer_id, Data::Text(String::new()));

            match bearer {
                Data::Text(bearer) => {
                    let bearer = bearer.replace("Bearer ", "");

                    let jwt_salt = payload.get_property(String::from("jwt_salt"), Data::Nothing);

                    let jwt_salt_value = match jwt_salt {
                        Data::Text(salt) => product_os_security::base64_decode(salt.as_str()),
                        _ => vec![],
                    };

                    let jwt_generator = product_os_security::JWTGenerator::new(
                        None,
                        None,
                        String::new(),
                        2_630_000,
                        String::new(),
                        255,
                    );
                    match jwt_generator.jwt_verify_auth(
                        &product_os_security::EmptyClaims::new(),
                        bearer.as_str(),
                        secret.as_bytes(),
                        jwt_salt_value.as_slice(),
                        None,
                    ) {
                        Ok(_) => Ok(payload),
                        Err(_) => Err(ProductOSError::GenericError(String::from(
                            "Token does not match",
                        ))),
                    }
                }
                _ => Err(ProductOSError::GenericError(String::from(
                    "No authorization header present",
                ))),
            }
        } else {
            Err(ProductOSError::GenericError(String::from("Header missing")))
        }
    }

    pub async fn oauth_token_auth<'a>(
        &self,
        payload: &'a Mapping,
    ) -> Result<&'a Mapping, ProductOSError> {
        let bearer_identifier = match match self.authentication_values.get("bearer_id") {
            Some(value) => value.to_owned(),
            None => AuthenticationValue {
                value: Value::String("Authorization".to_string()),
                header_name: Some("Authorization".to_string()),
                body_name: Some("Authorization".to_string()),
            },
        }
        .header_name
        {
            None => "Authorization".to_string(),
            Some(header_name) => header_name,
        };

        let client = match match self.authentication_values.get("client") {
            Some(value) => value.to_owned(),
            None => AuthenticationValue {
                value: Value::String("Authorization".to_string()),
                header_name: Some("Authorization".to_string()),
                body_name: Some("Authorization".to_string()),
            },
        }
        .value
        {
            Value::String(s) => s,
            _ => String::from("unknown"),
        };

        let endpoint = match match self.authentication_values.get("endpoint") {
            Some(value) => value.to_owned(),
            None => AuthenticationValue {
                value: Value::String("Authorization".to_string()),
                header_name: Some("Authorization".to_string()),
                body_name: Some("Authorization".to_string()),
            },
        }
        .value
        {
            Value::String(s) => s,
            _ => String::from("http://sinkhole.nowhere"),
        };

        if payload.has_property("headers") {
            let mut bearer_id = String::from("headers.");
            bearer_id.push_str(bearer_identifier.as_str());

            let bearer = payload.get_property(bearer_id, Data::Text(String::new()));
            let scope = match payload
                .get_property(String::from("headers.scope"), Data::Text(String::new()))
            {
                Data::Text(s) => s,
                _ => String::new(),
            };

            match bearer {
                Data::Text(bearer) => {
                    let token = bearer.replace("Bearer ", "");

                    let requester = product_os_request::ProductOSRequestClient::new();
                    let mut request = requester.new_request(Method::POST, endpoint.as_str());

                    let mut body_map = serde_json::Map::new();
                    body_map.insert(String::from("client_id"), Value::String(client));
                    body_map.insert(String::from("token"), Value::String(token));
                    body_map.insert(
                        String::from("type"),
                        Value::String(String::from("access_encrypted")),
                    );
                    body_map.insert(String::from("scope"), Value::String(scope));

                    let body = Value::Object(body_map);

                    requester.set_body_json(&mut request, body).await;

                    match requester.request(request).await {
                        Ok(_) => Ok(payload),
                        Err(_) => Err(ProductOSError::GenericError(String::from("Invalid token"))),
                    }
                }
                _ => Err(ProductOSError::GenericError(String::from(
                    "No authorization header present",
                ))),
            }
        } else {
            Err(ProductOSError::GenericError(String::from("Header missing")))
        }
    }

    #[allow(clippy::unused_async, clippy::too_many_lines)]
    pub async fn client_password_auth<'a>(
        &self,
        payload: &'a Mapping,
    ) -> Result<&'a Mapping, ProductOSError> {
        let client_id = match self.authentication_values.get("client_id") {
            Some(value) => value.to_owned(),
            None => AuthenticationValue {
                value: Value::String("Authorization".to_string()),
                header_name: Some("Authorization".to_string()),
                body_name: Some("Authorization".to_string()),
            },
        };

        let password_id = match self.authentication_values.get("password_id") {
            Some(value) => value.to_owned(),
            None => AuthenticationValue {
                value: Value::String("Authorization".to_string()),
                header_name: Some("Authorization".to_string()),
                body_name: Some("Authorization".to_string()),
            },
        };

        /*
        let secret = match match self.authentication_values.get("secret") {
            Some(value) => value.to_owned(),
            None => AuthenticationValue {
                value: Value::String("Authorization".to_string()),
                header_name: Some("Authorization".to_string()),
                body_name: Some("Authorization".to_string()),
            }
        }.value {
            Value::String(s) => s,
            _ => product_os_security::RandomGenerator::get_random_alphanumeric_one_time(10).to_string()
        };
        */

        let mut client_identifier = String::new();
        client_identifier.push_str(
            match client_id.header_name {
                None => match client_id.body_name {
                    None => String::from("client"),
                    Some(s) => s.clone(),
                },
                Some(s) => s.clone(),
            }
            .as_str(),
        );
        let client_defined = match self.authentication_values.get(client_identifier.as_str()) {
            None => String::new(),
            Some(client) => match &client.value {
                Value::String(s) => s.to_owned(),
                _ => String::new(),
            },
        };

        let mut password_identifier = String::new();
        password_identifier.push_str(
            match password_id.header_name {
                None => match password_id.body_name {
                    None => String::from("password"),
                    Some(s) => s.clone(),
                },
                Some(s) => s.clone(),
            }
            .as_str(),
        );
        let password_defined = match self.authentication_values.get(password_identifier.as_str()) {
            None => String::new(),
            Some(password) => match &password.value {
                Value::String(s) => s.to_owned(),
                _ => String::new(),
            },
        };

        let payload_type = match payload.get_property(String::from("payload_type"), Data::Invalid) {
            Data::Text(s) => s,
            _ => match self.authentication_values.get("payload_type") {
                None => String::from("body"),
                Some(payload_type) => match &payload_type.value {
                    Value::String(s) => s.to_owned(),
                    _ => String::from("body"),
                },
            },
        };

        match payload_type.as_str() {
            "body" => {
                if payload.has_property("body") {
                    let client = payload.get_property(client_identifier, Data::Text(String::new()));
                    let password =
                        payload.get_property(password_identifier, Data::Text(String::new()));

                    if client == Data::Text(client_defined)
                        && password == Data::Text(password_defined)
                    {
                        Ok(payload)
                    } else {
                        Err(ProductOSError::GenericError(String::from(
                            "Client or Password does not match",
                        )))
                    }
                } else {
                    Err(ProductOSError::GenericError(String::from("Body missing")))
                }
            }
            "head" => {
                if payload.has_property("headers") {
                    let client = payload.get_property(client_identifier, Data::Text(String::new()));
                    let password =
                        payload.get_property(password_identifier, Data::Text(String::new()));

                    if client == Data::Text(client_defined)
                        && password == Data::Text(password_defined)
                    {
                        Ok(payload)
                    } else {
                        Err(ProductOSError::GenericError(String::from(
                            "Client or Password does not match",
                        )))
                    }
                } else {
                    Err(ProductOSError::GenericError(String::from("Header missing")))
                }
            }
            _ => Err(ProductOSError::GenericError(String::from(
                "Payload type not valid",
            ))),
        }
    }

    #[allow(clippy::too_many_lines)]
    pub async fn ensure_valid_token(
        &self,
        payload: Option<Mapping>,
    ) -> Result<AuthenticationToken, ProductOSError> {
        let payload = match payload {
            None => Mapping::new_value(Data::JSON(Value::Object(serde_json::Map::new()))),
            Some(p) => p,
        };

        let token_uri = match self.authentication_values.get("token_uri") {
            None => {
                return Err(ProductOSError::GenericError(String::from(
                    "token_uri does not exist",
                )))
            }
            Some(token_uri) => match &token_uri.value {
                Value::String(s) => s.to_owned(),
                _ => {
                    return Err(ProductOSError::GenericError(String::from(
                        "token_uri is not valid",
                    )))
                }
            },
        };

        let refresh_method = match self.authentication_values.get("refresh_method") {
            None => {
                return Err(ProductOSError::GenericError(String::from(
                    "refresh_method does not exist",
                )))
            }
            Some(refresh_method) => match &refresh_method.value {
                Value::String(s) => product_os_request::Method::from_str(s.as_str()),
                _ => {
                    return Err(ProductOSError::GenericError(String::from(
                        "refresh_method is not valid",
                    )))
                }
            },
        };

        let grant_type_id = match self.authentication_values.get("grant_type_id") {
            None => String::from("grant_type"),
            Some(grant_type_id) => match &grant_type_id.value {
                Value::String(s) => s.to_owned(),
                _ => {
                    return Err(ProductOSError::GenericError(String::from(
                        "grant_type_id is not valid",
                    )))
                }
            },
        };

        let grant_type = match self.authentication_values.get("grant_type") {
            None => {
                return Err(ProductOSError::GenericError(String::from(
                    "grant_type does not exist",
                )))
            }
            Some(grant_type) => match &grant_type.value {
                Value::String(s) => s.to_owned(),
                _ => {
                    return Err(ProductOSError::GenericError(String::from(
                        "grant_type is not valid",
                    )))
                }
            },
        };

        let client = match payload.get_property(String::from("client"), Data::Invalid) {
            Data::Text(s) => s,
            _ => match self.authentication_values.get("client") {
                None => {
                    return Err(ProductOSError::GenericError(String::from(
                        "client does not exist",
                    )))
                }
                Some(client) => match &client.value {
                    Value::String(s) => s.to_owned(),
                    _ => {
                        return Err(ProductOSError::GenericError(String::from(
                            "client is not valid",
                        )))
                    }
                },
            },
        };

        let client_id = match self.authentication_values.get("client_id") {
            None => String::from("client"),
            Some(client_id) => match &client_id.value {
                Value::String(s) => s.to_owned(),
                _ => {
                    return Err(ProductOSError::GenericError(String::from(
                        "client_id is not valid",
                    )))
                }
            },
        };

        let secret = match payload.get_property(String::from("secret"), Data::Invalid) {
            Data::Text(s) => s,
            _ => match self.authentication_values.get("secret") {
                None => {
                    return Err(ProductOSError::GenericError(String::from(
                        "secret does not exist",
                    )))
                }
                Some(secret) => match &secret.value {
                    Value::String(s) => s.to_owned(),
                    _ => {
                        return Err(ProductOSError::GenericError(String::from(
                            "secret is not valid",
                        )))
                    }
                },
            },
        };

        let secret_id = match self.authentication_values.get("secret_id") {
            None => String::from("secret"),
            Some(secret_id) => match &secret_id.value {
                Value::String(s) => s.to_owned(),
                _ => {
                    return Err(ProductOSError::GenericError(String::from(
                        "secret_id is not valid",
                    )))
                }
            },
        };

        let error_id = match self.authentication_values.get("error_id") {
            None => String::from("error"),
            Some(error_id) => match &error_id.value {
                Value::String(s) => s.to_owned(),
                _ => {
                    return Err(ProductOSError::GenericError(String::from(
                        "error_id is not valid",
                    )))
                }
            },
        };

        let token_id = match self.authentication_values.get("token_id") {
            None => String::from("access_token"),
            Some(token_id) => match &token_id.value {
                Value::String(s) => s.to_owned(),
                _ => {
                    return Err(ProductOSError::GenericError(String::from(
                        "token_id is not valid",
                    )))
                }
            },
        };

        let token = match self.authentication_values.get("token") {
            None => String::new(),
            Some(token) => match &token.value {
                Value::String(s) => s.to_owned(),
                _ => {
                    return Err(ProductOSError::GenericError(String::from(
                        "token is not valid",
                    )))
                }
            },
        };

        let expires = if let Ok(d) = chrono::NaiveDateTime::from_str(
            match payload.get_property(String::from("expires"), Data::Invalid) {
                Data::Text(s) => s,
                _ => String::new(),
            }
            .as_str(),
        ) {
            chrono::Utc::from_utc_datetime(&chrono::Utc, &d)
        } else {
            let utc = chrono::DateTime::from_timestamp_millis(0)
                .unwrap()
                .naive_utc();
            chrono::Utc::from_utc_datetime(&chrono::Utc, &utc)
        };

        let expires_id = match self.authentication_values.get("expires_id") {
            None => String::from("expires"),
            Some(expires_id) => match &expires_id.value {
                Value::String(s) => s.to_owned(),
                _ => {
                    return Err(ProductOSError::GenericError(String::from(
                        "expires_id is not valid",
                    )))
                }
            },
        };

        let now = chrono::Utc::now();

        if expires < now {
            let _requester = product_os_request::ProductOSRequestClient::new();

            {
                let requester = product_os_request::ProductOSRequestClient::new();
                let mut request = requester.new_request(refresh_method.clone(), token_uri.as_str());

                match refresh_method {
                    Method::GET => {
                        let mut query = BTreeMap::new();
                        query.insert(grant_type_id, grant_type);
                        query.insert(client_id, client);
                        query.insert(secret_id, secret);

                        request.set_query(query);
                    }
                    Method::POST => {
                        let mut map = serde_json::Map::new();
                        map.insert(grant_type_id, Value::String(grant_type));
                        map.insert(client_id, Value::String(client));
                        map.insert(secret_id, Value::String(secret));

                        let body = Value::Object(map);

                        requester.set_body_json(&mut request, body).await;
                    }
                    _ => {
                        return Err(ProductOSError::GenericError(String::from(
                            "Invalid request method for connector",
                        )))
                    }
                }

                match requester.request(request).await {
                    Ok(response) => match requester.json(response).await {
                        Ok(json) => match json {
                            Value::Object(o) => match o.get(error_id.as_str()) {
                                None => {
                                    let token = match o.get(token_id.as_str()) {
                                        None => {
                                            return Err(ProductOSError::GenericError(String::from(
                                                "No token data provided",
                                            )))
                                        }
                                        Some(tok) => match tok {
                                            Value::String(t) => t.clone(),
                                            _ => {
                                                return Err(ProductOSError::GenericError(
                                                    String::from("Invalid token data format"),
                                                ))
                                            }
                                        },
                                    };

                                    let expires = match o.get(expires_id.as_str()) {
                                        None => None,
                                        Some(tok) => match tok {
                                            Value::String(t) => Some(t.clone()),
                                            _ => {
                                                return Err(ProductOSError::GenericError(
                                                    String::from("Invalid expires data format"),
                                                ))
                                            }
                                        },
                                    };

                                    Ok(AuthenticationToken { token, expires })
                                }
                                Some(_error) => Err(ProductOSError::GenericError(String::from(
                                    "OAuth token endpoint rejected refresh",
                                ))),
                            },
                            _ => Err(ProductOSError::GenericError(String::from(
                                "Invalid response data format",
                            ))),
                        },
                        Err(_e) => Err(ProductOSError::GenericError(String::from(
                            "OAuth token endpoint response could not be parsed",
                        ))),
                    },
                    Err(_e) => Err(ProductOSError::GenericError(String::from(
                        "OAuth token endpoint request failed",
                    ))),
                }
            }
        } else {
            Ok(AuthenticationToken {
                token,
                expires: Some(expires.timestamp().to_string()),
            })
        }
    }
}
