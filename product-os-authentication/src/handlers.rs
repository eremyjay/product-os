//! HTTP handlers and Feature registry integration.

use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::Utc;
use parking_lot::Mutex;
use product_os_capabilities::{async_trait, Feature, RegistryFeature, What};
use product_os_routing::shared::{Body, IntoResponse, Response, ResponseBuilder, StatusCode};
use product_os_routing::{ProductOSRouter, ProductOSRouterError};

use crate::error::ProductOSAuthError;
use crate::service::ProductOSAuthentication;

fn auth_error_to_router(e: ProductOSAuthError) -> ProductOSRouterError {
    match e {
        ProductOSAuthError::StorageError(msg) => ProductOSRouterError::Authentication(msg),
        ProductOSAuthError::IdentityError(msg) => ProductOSRouterError::Authentication(msg),
        ProductOSAuthError::PasswordError(msg) => ProductOSRouterError::Authentication(msg),
        ProductOSAuthError::ProviderError(msg) => ProductOSRouterError::Authentication(msg),
        ProductOSAuthError::ConfigError(msg) => ProductOSRouterError::Authentication(msg),
        ProductOSAuthError::RateLimited => {
            ProductOSRouterError::RateLimited("Too many authentication attempts".to_string())
        }
    }
}

fn json_response(value: serde_json::Value) -> Result<Response, ProductOSRouterError> {
    ResponseBuilder::new()
        .status(StatusCode::OK)
        .header("content-type", "application/json")
        .header("cache-control", "no-store")
        .header("pragma", "no-cache")
        .body(Body::from(value.to_string()))
        .map_err(|_| ProductOSRouterError::Body("Error".to_string()))
}

fn extract_query(body: &serde_json::Value) -> BTreeMap<String, String> {
    body.get("query")
        .and_then(|q| q.as_object())
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

// Public acknowledgements must not reveal whether an account exists. Keep
// legacy field types; user_created is deliberately no longer an identity signal.
fn ephemeral_init_response(email: &str, expiry_minutes: u32) -> serde_json::Value {
    serde_json::json!({
        "email": email.trim().to_ascii_lowercase(),
        "code_sent": "true",
        "expires_at": (Utc::now() + chrono::Duration::minutes(i64::from(expiry_minutes))).to_rfc3339(),
        "user_created": "false",
    })
}

async fn finish_public_attempt(started: tokio::time::Instant) {
    // Remove ordinary lookup/hash timing differences without blocking a worker.
    tokio::time::sleep_until(started + std::time::Duration::from_millis(500)).await;
}

fn insert_display_claims(
    claims: &mut serde_json::Map<String, serde_json::Value>,
    profile: &serde_json::Value,
) {
    if let Some(profile) = profile.as_object() {
        for (name, value) in profile {
            // Profiles can originate in public sign-up requests. Only display
            // claims may cross into a server-signed token; never sign caller-
            // supplied roles, scopes, verification flags, or protocol claims.
            if matches!(
                name.as_str(),
                "name"
                    | "given_name"
                    | "family_name"
                    | "middle_name"
                    | "nickname"
                    | "preferred_username"
                    | "profile"
                    | "picture"
                    | "website"
                    | "locale"
                    | "zoneinfo"
            ) {
                claims.insert(name.clone(), value.clone());
            }
        }
    }
}

fn issue_tokens_for_user(
    auth: &ProductOSAuthentication,
    user: &crate::user::ProductOSUser,
    access_token: Option<String>,
) -> Result<serde_json::Value, ProductOSRouterError> {
    let user_id = user.get_user_id().to_string();
    let private_key = auth.token_signing_private_key().ok_or_else(|| {
        ProductOSRouterError::Authentication("Token signing key is not configured".to_string())
    })?;
    let now = Utc::now();
    let mut claims = serde_json::Map::new();
    claims.insert(
        "iss".into(),
        serde_json::Value::String(auth.token_issuer().to_owned()),
    );
    claims.insert("sub".into(), serde_json::Value::String(user_id));
    claims.insert(
        "aud".into(),
        serde_json::Value::String(auth.client_id().to_owned()),
    );
    claims.insert("iat".into(), serde_json::Value::from(now.timestamp()));
    claims.insert(
        "exp".into(),
        serde_json::Value::from(now.timestamp() + i64::from(auth.token_lifetime())),
    );
    claims.insert("auth_time".into(), serde_json::Value::from(now.timestamp()));
    insert_display_claims(&mut claims, &user.get_profile());
    let id_token = product_os_security::quantum_jwt::sign(
        &serde_json::Value::Object(claims),
        Some(auth.token_signing_key_id()),
        private_key,
    )
    .map_err(|_| ProductOSRouterError::Authentication("Failed to sign identity token".into()))?;

    let mut response = serde_json::json!({ "id_token": id_token });
    if let Some(access_token) = access_token {
        response["access_token"] = serde_json::Value::String(access_token);
    }
    Ok(response)
}

async fn authentication_response(
    auth: &ProductOSAuthentication,
    user: crate::user::ProductOSUser,
) -> Result<Response, ProductOSRouterError> {
    #[cfg(feature = "issue_token")]
    let (user, access_token) = auth
        .issue_session_token(user)
        .await
        .map_err(auth_error_to_router)?;
    #[cfg(feature = "issue_token")]
    let access_token = Some(access_token);
    #[cfg(not(feature = "issue_token"))]
    let (user, access_token) = (user, None);

    let value = issue_tokens_for_user(auth, &user, access_token)?;
    json_response(value)
}

impl ProductOSAuthentication {
    pub async fn create_user(
        &self,
        _: BTreeMap<String, String>,
        body: serde_json::Value,
    ) -> Result<Response, ProductOSRouterError> {
        let b = body
            .as_object()
            .ok_or_else(|| ProductOSRouterError::Body("Invalid body".to_string()))?;

        let email = b
            .get("email")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ProductOSRouterError::Body("email is missing".to_string()))?;

        let profile = b
            .get("profile")
            .ok_or_else(|| ProductOSRouterError::Body("profile is missing".to_string()))?;

        let password = b
            .get("password")
            .and_then(|v| v.as_str())
            .map(str::to_string);

        let started = tokio::time::Instant::now();
        let result = self
            .create(email.to_owned(), profile.to_owned(), password)
            .await;
        finish_public_attempt(started).await;
        // A new registration retains its existing user_id response. All other
        // outcomes return an indistinguishable opaque receipt, not an existing
        // account's identifier. Trusted service methods retain precise errors.
        let user_id = match result {
            Ok(user) => user.get_user_id(),
            Err(ProductOSAuthError::RateLimited) => {
                return Err(auth_error_to_router(ProductOSAuthError::RateLimited))
            }
            Err(_) => uuid::Uuid::new_v4(),
        };
        json_response(serde_json::json!({
            "user_id": user_id.to_string(),
            "email": email.trim().to_ascii_lowercase(),
        }))
    }

    pub async fn activate_user(
        &self,
        _: BTreeMap<String, String>,
        body: serde_json::Value,
    ) -> Result<Response, ProductOSRouterError> {
        let b = body
            .as_object()
            .ok_or_else(|| ProductOSRouterError::Body("Invalid body".to_string()))?;

        let email = b
            .get("email")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ProductOSRouterError::Body("email is missing".to_string()))?;

        let code = b
            .get("code")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ProductOSRouterError::Body("activation code is missing".to_string()))?;

        let started = tokio::time::Instant::now();
        let result = self.activate(email.to_owned(), code.to_string()).await;
        finish_public_attempt(started).await;
        match result {
            Ok(true) => json_response(serde_json::json!({
                "email": email,
                "active": "true",
            })),
            Err(ProductOSAuthError::RateLimited) => {
                Err(auth_error_to_router(ProductOSAuthError::RateLimited))
            }
            _ => Err(ProductOSRouterError::Authentication(
                "Incorrect username or activation code".into(),
            )),
        }
    }

    pub async fn authenticate_user(
        &self,
        query: BTreeMap<String, String>,
        body: serde_json::Value,
    ) -> Result<Response, ProductOSRouterError> {
        let started = tokio::time::Instant::now();
        let result = async {
            let mut query = query;
            if query.is_empty() {
                query = extract_query(&body);
            }

            let b = body
                .as_object()
                .ok_or_else(|| ProductOSRouterError::Body("Invalid body".to_string()))?;

            let method = b.get("method").and_then(|v| v.as_str()).ok_or_else(|| {
                ProductOSRouterError::Body("activation method is missing".to_string())
            })?;

            match method {
                "email_password" => {
                    let email = b.get("email").and_then(|v| v.as_str()).ok_or_else(|| {
                        ProductOSRouterError::Body("email is missing".to_string())
                    })?;
                    let password = b.get("password").and_then(|v| v.as_str()).ok_or_else(|| {
                        ProductOSRouterError::Body("password is missing".to_string())
                    })?;

                    match self.authenticate_with_email_password(email, password).await {
                        Ok(user) => authentication_response(self, user).await,
                        Err(e) => Err(auth_error_to_router(e)),
                    }
                }
                "email_code" => {
                    let email = b.get("email").and_then(|v| v.as_str()).ok_or_else(|| {
                        ProductOSRouterError::Body("email is missing".to_string())
                    })?;
                    let code = b
                        .get("code")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| ProductOSRouterError::Body("code is missing".to_string()))?;

                    match self
                        .complete_authenticate_with_email_token(email, code)
                        .await
                    {
                        Ok(user) => authentication_response(self, user).await,
                        Err(e) => Err(auth_error_to_router(e)),
                    }
                }
                "one_time_code" => {
                    let email = b.get("email").and_then(|v| v.as_str()).ok_or_else(|| {
                        ProductOSRouterError::Body("email is missing".to_string())
                    })?;
                    let code = b
                        .get("code")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| ProductOSRouterError::Body("code is missing".to_string()))?;

                    match self.complete_one_time_code(email, code).await {
                        Ok(user) => authentication_response(self, user).await,
                        Err(e) => Err(auth_error_to_router(e)),
                    }
                }
                _ => Err(ProductOSRouterError::Body("method is invalid".to_string())),
            }
        }
        .await;
        finish_public_attempt(started).await;
        result
    }

    pub async fn authenticate_user_init(
        &self,
        _: BTreeMap<String, String>,
        body: serde_json::Value,
    ) -> Result<Response, ProductOSRouterError> {
        let b = body
            .as_object()
            .ok_or_else(|| ProductOSRouterError::Body("Invalid body".to_string()))?;

        let method = b.get("method").and_then(|v| v.as_str()).ok_or_else(|| {
            ProductOSRouterError::Body("activation method is missing".to_string())
        })?;

        let started = tokio::time::Instant::now();
        match method {
            "email_code" => {
                let email = b
                    .get("email")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| ProductOSRouterError::Body("email is missing".to_string()))?;
                let profile = b.get("profile").cloned();

                let result = self.init_email_code_for_http(email, profile).await;
                finish_public_attempt(started).await;
                if matches!(result, Err(ProductOSAuthError::RateLimited)) {
                    return Err(auth_error_to_router(ProductOSAuthError::RateLimited));
                }
                json_response(ephemeral_init_response(
                    email,
                    self.email_code_settings().expiry_minutes,
                ))
            }
            "one_time_code" => {
                let email = b
                    .get("email")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| ProductOSRouterError::Body("email is missing".to_string()))?;
                let profile = b.get("profile").cloned();

                let result = self.init_one_time_code(email, profile).await;
                finish_public_attempt(started).await;
                if matches!(result, Err(ProductOSAuthError::RateLimited)) {
                    return Err(auth_error_to_router(ProductOSAuthError::RateLimited));
                }
                json_response(ephemeral_init_response(
                    email,
                    self.one_time_code_settings().expiry_minutes,
                ))
            }
            _ => Err(ProductOSRouterError::Body("method is invalid".to_string())),
        }
    }

    pub async fn verify_user_authentication(
        &self,
        _: BTreeMap<String, String>,
        body: serde_json::Value,
    ) -> Result<Response, ProductOSRouterError> {
        let b = body
            .as_object()
            .ok_or_else(|| ProductOSRouterError::Body("Invalid body".to_string()))?;

        let token = b
            .get("token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| ProductOSRouterError::Body("token is missing".to_string()))?
            .to_string();

        let scope = b.get("scope").and_then(|v| v.as_str()).map(str::to_string);

        #[cfg(feature = "issue_token")]
        {
            match self.verify_authentication(token.as_str(), scope).await {
                Ok(result) => {
                    let json_value: serde_json::Value = result.into_iter().collect();
                    json_response(json_value)
                }
                Err(e) => Err(auth_error_to_router(e)),
            }
        }
        #[cfg(not(feature = "issue_token"))]
        {
            let _ = token;
            let _ = scope;
            Err(ProductOSRouterError::Authentication(String::from(
                "Not supported",
            )))
        }
    }
}

#[async_trait]
impl Feature for ProductOSAuthentication {
    fn identifier(&self) -> String {
        "Authentication".to_string()
    }

    async fn register(
        &self,
        feature: Arc<dyn Feature>,
        base_path: String,
        router: &mut ProductOSRouter,
    ) -> RegistryFeature {
        crate::auth_handler::register_routes(&base_path, router, feature.clone());

        let mut path = base_path;
        path.push_str("/*sub_path");

        RegistryFeature {
            identifier: "Authentication".to_string(),
            paths: vec![path],
            feature: Some(feature),
            feature_mut: None,
        }
    }

    async fn register_mut(
        &self,
        _feature: Arc<Mutex<dyn Feature>>,
        _base_path: String,
        _router: &mut ProductOSRouter,
    ) -> RegistryFeature {
        panic!("Mutable authentication not allowed to be registered")
    }

    async fn request(
        &self,
        action: &What,
        input: &Option<serde_json::Value>,
        _semver: &str,
    ) -> Response {
        let path = match action {
            What::Characteristic(p) => p.as_str(),
            What::Id(_) => "",
        };

        let body = input.clone().unwrap_or_default();
        let query = extract_query(&body);
        let params = BTreeMap::new();

        let result = if path.ends_with("/user/create") {
            self.create_user(params, body).await
        } else if path.ends_with("/user/activate") {
            self.activate_user(params, body).await
        } else if path.ends_with("/user/authenticate/init") {
            self.authenticate_user_init(params, body).await
        } else if path.ends_with("/user/authenticate/verify") {
            self.verify_user_authentication(params, body).await
        } else if path.ends_with("/user/authenticate") {
            self.authenticate_user(query, body).await
        } else {
            Err(ProductOSRouterError::Query("Not implemented".to_string()))
        };

        match result {
            Ok(response) => response.into_response(),
            Err(error) => {
                let status = error.status_code();
                let public_message =
                    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
                        "Authentication failed"
                    } else if status == StatusCode::BAD_REQUEST {
                        "Invalid request"
                    } else if status == StatusCode::TOO_MANY_REQUESTS {
                        "Too many requests"
                    } else {
                        "Authentication service unavailable"
                    };
                ResponseBuilder::new()
                    .status(status)
                    .header("content-type", "application/json")
                    .header("cache-control", "no-store")
                    .body(Body::from(
                        serde_json::json!({"error": public_message}).to_string(),
                    ))
                    .unwrap_or_default()
                    .into_response()
            }
        }
    }

    async fn request_mut(
        &mut self,
        action: &What,
        input: &Option<serde_json::Value>,
        semver: &str,
    ) -> Response {
        self.request(action, input, semver).await
    }
}

#[cfg(test)]
mod security_tests {
    #[test]
    fn public_profiles_cannot_inject_authorization_or_verified_claims() {
        let mut claims = serde_json::Map::new();
        claims.insert("sub".into(), serde_json::json!("real-user"));
        super::insert_display_claims(
            &mut claims,
            &serde_json::json!({
                "sub": "victim", "role": "admin", "roles": ["admin"],
                "scope": "admin", "email_verified": true, "nbf": 0,
                "name": "Display Name"
            }),
        );
        assert_eq!(
            claims,
            serde_json::json!({"sub": "real-user", "name": "Display Name"})
                .as_object()
                .unwrap()
                .clone()
        );
    }
}
