//! Product OS Authentication service core.

#[cfg(feature = "issue_token")]
use std::collections::HashMap;
use std::sync::{atomic::AtomicI64, Arc};

use chrono::Utc;
use parking_lot::Mutex;
use product_os_log_trace::LogTrace;
use product_os_security::{SeedableRng, StdRng, RNG};
use product_os_store::{
    Expression, Fields, ProductOSRelationalObject, ProductOSRelationalStore, Value,
};
use uuid::Uuid;

#[cfg(any(feature = "issue_token", feature = "authentication_layer"))]
use product_os_command_control::ProductOSController;

use crate::config::{Authentication, PROVIDER_EMAIL, PROVIDER_ONE_TIME_CODE};
use crate::email_allowlist::EmailAllowlistSettings;
use crate::ephemeral_code::{
    activation_payload, can_complete_ephemeral_auth, ephemeral_expires_at,
    generate_activation_code, generate_code, promote_after_ephemeral_complete,
    store_ephemeral_code, verify_activation_diagnostic, verify_ephemeral_diagnostic,
    ActivationCodeSettings, EphemeralCodeFlowSettings, EphemeralCodeInitResult,
};
use crate::error::ProductOSAuthError;
use crate::rate_limit::allow_attempt;
use crate::user::{
    session_token_digest, ProductOSLockedReason, ProductOSUser, ProductOSUserStatus,
    ProductOSUserStatusType,
};

#[cfg(feature = "outbound_messaging")]
use product_os_messaging::{EmailMessage, OutboundMessage, OutboundProvider};

/// Wrapper to assert Send+Sync for RNG-backed generators behind Mutex.
struct SendSyncWrapper<T>(T);
unsafe impl<T> Send for SendSyncWrapper<T> {}
unsafe impl<T> Sync for SendSyncWrapper<T> {}

pub struct ProductOSAuthentication {
    log_trace: LogTrace,
    relational_store: Arc<ProductOSRelationalStore>,
    rate_limit_namespace: String,
    rate_limit_sweep_at: AtomicI64,

    #[cfg(any(feature = "issue_token", feature = "capabilities_integration"))]
    client_id: String,
    #[cfg(feature = "issue_token")]
    user_access_scope: String,
    #[cfg(any(feature = "issue_token", feature = "capabilities_integration"))]
    audience: String,
    #[cfg(feature = "capabilities_integration")]
    token_lifetime: u32,
    #[cfg(feature = "capabilities_integration")]
    token_issuer: String,
    #[cfg(feature = "capabilities_integration")]
    token_signing_key_id: String,
    #[cfg(feature = "capabilities_integration")]
    token_signing_private_key: Option<Vec<u8>>,

    random_generator: SendSyncWrapper<Arc<Mutex<product_os_security::RandomGenerator>>>,
    one_time_code_settings: EphemeralCodeFlowSettings,
    email_code_settings: EphemeralCodeFlowSettings,
    email_allowlist: EmailAllowlistSettings,
    activation_settings: ActivationCodeSettings,
    #[cfg(feature = "outbound_messaging")]
    message_provider: Option<Arc<dyn OutboundProvider>>,
}

impl ProductOSAuthentication {
    pub fn new(
        auth_config: &Authentication,
        relational_store: Arc<ProductOSRelationalStore>,
        #[cfg(any(feature = "issue_token", feature = "authentication_layer"))] controller: Option<
            Arc<Mutex<ProductOSController>>,
        >,
        #[cfg(feature = "issue_token")] oidc_base_path: String,
    ) -> Self {
        Self::new_with_log_trace(
            auth_config,
            relational_store,
            #[cfg(any(feature = "issue_token", feature = "authentication_layer"))]
            controller,
            #[cfg(feature = "issue_token")]
            oidc_base_path,
            LogTrace::noop(),
        )
    }

    /// Creates an authentication service with an explicitly supplied event hook.
    pub fn new_with_log_trace(
        auth_config: &Authentication,
        relational_store: Arc<ProductOSRelationalStore>,
        #[cfg(any(feature = "issue_token", feature = "authentication_layer"))] controller: Option<
            Arc<Mutex<ProductOSController>>,
        >,
        #[cfg(feature = "issue_token")] oidc_base_path: String,
        log_trace: LogTrace,
    ) -> Self {
        let _ = &auth_config.app_id;
        #[cfg(any(feature = "issue_token", feature = "authentication_layer"))]
        let _ = controller;
        #[cfg(feature = "issue_token")]
        let _ = oidc_base_path;

        #[allow(clippy::arc_with_non_send_sync)]
        let random_generator = Arc::new(Mutex::new(product_os_security::RandomGenerator::new(
            Some(RNG::Std(StdRng::from_entropy())),
        )));

        #[cfg(any(feature = "issue_token", feature = "capabilities_integration"))]
        let audience = auth_config.audience.clone();

        #[cfg(feature = "capabilities_integration")]
        let token_lifetime = auth_config.token_lifetime;

        #[cfg(feature = "capabilities_integration")]
        let token_issuer = if auth_config.issuer.trim().is_empty() {
            auth_config.app_id.clone()
        } else {
            auth_config.issuer.clone()
        };
        #[cfg(feature = "capabilities_integration")]
        let token_signing_key_id = if auth_config.token_signing_key_id.trim().is_empty() {
            auth_config.app_id.clone()
        } else {
            auth_config.token_signing_key_id.clone()
        };
        #[cfg(feature = "capabilities_integration")]
        let token_signing_private_key = {
            use base64::engine::general_purpose::STANDARD;
            use base64::Engine as _;
            STANDARD
                .decode(auth_config.token_signing_private_key.as_bytes())
                .ok()
                .filter(|key| product_os_security::keys::get_public_key(key).is_ok())
        };

        Self {
            log_trace,
            relational_store,
            rate_limit_namespace: if auth_config.app_id.trim().is_empty() {
                "product-os-authentication".into()
            } else {
                auth_config.app_id.trim().to_ascii_lowercase()
            },
            rate_limit_sweep_at: AtomicI64::new(Utc::now().timestamp()),
            random_generator: SendSyncWrapper(random_generator),
            one_time_code_settings: auth_config.one_time_code.clone(),
            email_code_settings: auth_config.email_code.clone(),
            email_allowlist: auth_config.email_allowlist.clone(),
            activation_settings: auth_config.activation.clone(),
            #[cfg(feature = "outbound_messaging")]
            message_provider: None,
            #[cfg(any(feature = "issue_token", feature = "capabilities_integration"))]
            client_id: auth_config.client_id.clone(),
            #[cfg(feature = "issue_token")]
            user_access_scope: auth_config.user_access_scopes.join(" "),
            #[cfg(any(feature = "issue_token", feature = "capabilities_integration"))]
            audience,
            #[cfg(feature = "capabilities_integration")]
            token_lifetime,
            #[cfg(feature = "capabilities_integration")]
            token_issuer,
            #[cfg(feature = "capabilities_integration")]
            token_signing_key_id,
            #[cfg(feature = "capabilities_integration")]
            token_signing_private_key,
        }
    }

    /// Returns the event hook used by this authentication service.
    pub fn log_trace(&self) -> &LogTrace {
        &self.log_trace
    }

    /// Injects an outbound provider used to deliver generated email-code
    /// content. Existing callers remain unchanged when no provider is set.
    #[cfg(feature = "outbound_messaging")]
    pub fn with_message_provider(mut self, provider: Arc<dyn OutboundProvider>) -> Self {
        self.message_provider = Some(provider);
        self
    }

    /// Returns whether an email address is admitted by the configured exact
    /// allowlist capability.
    pub fn is_email_allowed(&self, email: &str) -> bool {
        self.email_allowlist.allows(email)
    }

    #[cfg(feature = "capabilities_integration")]
    pub(crate) fn token_lifetime(&self) -> u32 {
        self.token_lifetime
    }

    #[cfg(feature = "capabilities_integration")]
    pub(crate) fn token_issuer(&self) -> &str {
        &self.token_issuer
    }

    #[cfg(feature = "capabilities_integration")]
    pub(crate) fn client_id(&self) -> &str {
        &self.client_id
    }

    #[cfg(feature = "capabilities_integration")]
    pub(crate) fn token_signing_key_id(&self) -> &str {
        &self.token_signing_key_id
    }

    #[cfg(feature = "capabilities_integration")]
    pub(crate) fn token_signing_private_key(&self) -> Option<&[u8]> {
        self.token_signing_private_key.as_deref()
    }

    pub fn one_time_code_settings(&self) -> &EphemeralCodeFlowSettings {
        &self.one_time_code_settings
    }

    pub fn email_code_settings(&self) -> &EphemeralCodeFlowSettings {
        &self.email_code_settings
    }

    async fn allow_auth_attempt(
        &self,
        key: String,
        limit: u16,
        window_seconds: u64,
    ) -> Result<bool, ProductOSAuthError> {
        let scope = format!("{}:{key}", self.rate_limit_namespace);
        allow_attempt(
            &self.relational_store,
            &self.rate_limit_sweep_at,
            &scope,
            limit,
            window_seconds,
        )
        .await
        .map_err(|error| {
            crate::events::emit_store_failed(&self.log_trace, "rate_limit_enforce", &error);
            ProductOSAuthError::StorageError("Failed to enforce authentication rate limit".into())
        })
    }

    // Match the exact credentials and account status that were verified. This
    // makes consumption atomic across service instances and prevents a stale
    // login from overwriting a concurrent lock, replacement code, or password.
    fn credential_snapshot(user: &ProductOSUser) -> Result<Expression, ProductOSAuthError> {
        Ok(Expression::And3(
            Box::new(Expression::EqualTo(
                "user_id".into(),
                user.user_id.to_string(),
            )),
            Box::new(Expression::In(
                "identity_secrets".into(),
                vec![Value::Json(
                    serde_json::to_value(&user.identity_secrets).map_err(|_| {
                        ProductOSAuthError::StorageError("Invalid credentials".into())
                    })?,
                )],
            )),
            Box::new(Expression::In(
                "status".into(),
                vec![Value::Json(serde_json::to_value(&user.status).map_err(
                    |_| ProductOSAuthError::StorageError("Invalid account status".into()),
                )?)],
            )),
        ))
    }

    fn session_snapshot(user: &ProductOSUser) -> Result<Expression, ProductOSAuthError> {
        Ok(Expression::And(
            Box::new(Self::credential_snapshot(user)?),
            Box::new(Expression::In(
                "sessions".into(),
                vec![Value::Json(serde_json::to_value(&user.sessions).map_err(
                    |_| ProductOSAuthError::StorageError("Invalid sessions".into()),
                )?)],
            )),
        ))
    }

    pub async fn create(
        &self,
        email: String,
        profile: serde_json::Value,
        password: Option<String>,
    ) -> Result<ProductOSUser, ProductOSAuthError> {
        crate::events::observe(&self.log_trace, "account_create", async {
            if !self
                .allow_auth_attempt(
                    format!("account-create:{}", email.trim().to_ascii_lowercase()),
                    3,
                    300,
                )
                .await?
            {
                return Err(ProductOSAuthError::RateLimited);
            }
            self.activation_settings
                .validate()
                .map_err(ProductOSAuthError::ConfigError)?;
            if !self.is_email_allowed(&email) {
                crate::events::emit_rejected(
                    &self.log_trace,
                    "account_create",
                    "email_not_allowed",
                );
                return Err(ProductOSAuthError::IdentityError(
                    "Email address is not allowed".into(),
                ));
            }
            let email = email.trim().to_ascii_lowercase();
            let activation = {
                let mut generator = self.random_generator.0.lock();
                generate_activation_code(&self.activation_settings, &mut *generator)
            };
            let activation_token = activation_payload(&activation).map_err(|error| {
                crate::events::emit_failed(
                    &self.log_trace,
                    "account_create",
                    "activation_protection_failed",
                );
                error
            })?;

            let user = match password {
                None => ProductOSUser::new(email, activation_token, profile),
                Some(pass) => {
                    ProductOSUser::new_with_password(email, activation_token, profile, pass)
                        .map_err(|_| {
                            crate::events::emit_failed(
                                &self.log_trace,
                                "account_create",
                                "password_protection_failed",
                            );
                            ProductOSAuthError::PasswordError("Failed to create user".to_string())
                        })?
                }
            };

            if let Err(error) = self
                .relational_store
                .insert(&user.relational_insert())
                .await
            {
                crate::events::emit_store_failed(&self.log_trace, "account_create", &error);
                return Err(ProductOSAuthError::StorageError(
                    "Failed to create user".to_string(),
                ));
            }

            crate::events::emit_completed(&self.log_trace, "account_create", "created");

            Ok(user)
        })
        .await
    }

    pub async fn activate(
        &self,
        email: String,
        supplied_activation_code: String,
    ) -> Result<bool, ProductOSAuthError> {
        crate::events::observe(&self.log_trace, "activation", async {
            let email = email.trim().to_ascii_lowercase();
            if !self
                .allow_auth_attempt(format!("activation:{email}"), 10, 300)
                .await?
            {
                crate::events::emit_rejected(&self.log_trace, "activation", "rate_limited");
                return Err(ProductOSAuthError::RateLimited);
            }
            if !self.is_email_allowed(&email) {
                crate::events::emit_rejected(&self.log_trace, "activation", "email_not_allowed");
                return Err(ProductOSAuthError::PasswordError(
                    "Incorrect username or activation code".to_string(),
                ));
            }
            match self
                .relational_store
                .get_one::<ProductOSUser>(&ProductOSUser::relational_query_basic(
                    product_os_store::Fields::All,
                    Some(Expression::EqualTo("email".to_string(), email)),
                ))
                .await
            {
                Ok(Some(mut user)) => match &user.status.status {
                    ProductOSUserStatusType::Created(activation_code) => {
                        verify_activation_diagnostic(activation_code, &supplied_activation_code)
                            .map_err(|rejection| {
                                if rejection
                                    == crate::ephemeral_code::CodeRejection::InvalidStoredPayload
                                {
                                    crate::events::emit_failed(
                                        &self.log_trace,
                                        "activation_verify",
                                        rejection.reason(),
                                    );
                                } else {
                                    crate::events::emit_rejected(
                                        &self.log_trace,
                                        "activation_verify",
                                        rejection.reason(),
                                    );
                                }
                                ProductOSAuthError::PasswordError(
                                    "Incorrect username or activation code".to_string(),
                                )
                            })?;
                        let snapshot = Self::credential_snapshot(&user)?;
                        user.status.status = ProductOSUserStatusType::Provisioned;
                        user.updated_at = Utc::now();
                        let written = self
                            .relational_store
                            .update(&ProductOSUser::relational_update_custom(
                                Fields::SpecificString(vec!["status".into(), "updated_at".into()]),
                                vec![
                                    Value::Json(serde_json::to_value(&user.status).unwrap()),
                                    Value::DateTime(user.updated_at),
                                ],
                                snapshot,
                                None,
                            ))
                            .await
                            .map_err(|error| {
                                crate::events::emit_store_failed(
                                    &self.log_trace,
                                    "activation_update",
                                    &error,
                                );
                                ProductOSAuthError::PasswordError(
                                    "Failed to activate user".to_string(),
                                )
                            })?;
                        if written.rows_affected != 1 {
                            return Err(ProductOSAuthError::PasswordError(
                                "Failed to activate user".into(),
                            ));
                        }
                        crate::events::emit_completed(
                            &self.log_trace,
                            "activation",
                            "activation_updated",
                        );
                        Ok(true)
                    }
                    ProductOSUserStatusType::Provisioned | ProductOSUserStatusType::Active => {
                        // An already-consumed activation credential cannot prove
                        // possession or disclose that this address has an account.
                        crate::events::emit_rejected(
                            &self.log_trace,
                            "activation",
                            "already_activated",
                        );
                        Err(ProductOSAuthError::PasswordError(
                            "Incorrect username or activation code".into(),
                        ))
                    }
                    ProductOSUserStatusType::Locked(_) => {
                        crate::events::emit_rejected(
                            &self.log_trace,
                            "activation",
                            "account_locked",
                        );
                        Ok(false)
                    }
                },
                Ok(None) => {
                    crate::events::emit_rejected(
                        &self.log_trace,
                        "activation_lookup",
                        "account_missing",
                    );
                    Err(ProductOSAuthError::PasswordError(
                        "Incorrect username or activation code".to_string(),
                    ))
                }
                Err(error) => {
                    crate::events::emit_store_failed(&self.log_trace, "activation_lookup", &error);
                    Err(ProductOSAuthError::PasswordError(
                        "Incorrect username or activation code".to_string(),
                    ))
                }
            }
        })
        .await
    }

    pub async fn authenticate_with_email_password(
        &self,
        email: &str,
        password: &str,
    ) -> Result<ProductOSUser, ProductOSAuthError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.authentication.authenticate_with_email_password",
                    product_os_log_trace::spans::SpanKind::Internal,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            crate::events::observe(&self.log_trace, "password", async {
                let email = email.trim().to_ascii_lowercase();
                if !self
                    .allow_auth_attempt(format!("password:{email}"), 10, 60)
                    .await?
                {
                    crate::events::emit_rejected(&self.log_trace, "password", "rate_limited");
                    return Err(ProductOSAuthError::RateLimited);
                }
                if !self.is_email_allowed(&email) {
                    crate::events::emit_rejected(&self.log_trace, "password", "email_not_allowed");
                    return Err(ProductOSAuthError::PasswordError(
                        "Incorrect username or password".to_string(),
                    ));
                }
                let user = self
                    .relational_store
                    .get_one::<ProductOSUser>(&ProductOSUser::relational_query_basic(
                        product_os_store::Fields::All,
                        Some(Expression::EqualTo("email".to_string(), email)),
                    ))
                    .await
                    .map_err(|error| {
                        crate::events::emit_store_failed(
                            &self.log_trace,
                            "password_lookup",
                            &error,
                        );
                        ProductOSAuthError::PasswordError(
                            "Incorrect username or password".to_string(),
                        )
                    })?
                    .ok_or_else(|| {
                        crate::events::emit_rejected(
                            &self.log_trace,
                            "password_lookup",
                            "account_missing",
                        );
                        ProductOSAuthError::PasswordError(
                            "Incorrect username or password".to_string(),
                        )
                    })?;

                if !user.can_login() {
                    crate::events::emit_rejected(&self.log_trace, "password", "login_state_denied");
                    return Err(ProductOSAuthError::PasswordError(
                        "Incorrect username or password".to_string(),
                    ));
                }

                if !user.check_password(password).unwrap_or(false) {
                    crate::events::emit_rejected(
                        &self.log_trace,
                        "password_verify",
                        "password_rejected",
                    );
                    return Err(ProductOSAuthError::PasswordError(
                        "Incorrect username or password".to_string(),
                    ));
                }

                crate::events::emit_completed(&self.log_trace, "password", "credential_verified");
                Ok(user)
            })
            .await
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    pub async fn init_one_time_code(
        &self,
        email: &str,
        profile: Option<serde_json::Value>,
    ) -> Result<EphemeralCodeInitResult, ProductOSAuthError> {
        self.init_ephemeral_code(
            email,
            profile,
            PROVIDER_ONE_TIME_CODE,
            &self.one_time_code_settings,
        )
        .await
    }

    pub async fn complete_one_time_code(
        &self,
        email: &str,
        code: &str,
    ) -> Result<ProductOSUser, ProductOSAuthError> {
        self.complete_ephemeral_code(email, code, PROVIDER_ONE_TIME_CODE)
            .await
    }

    // HTTP delivery is detached from the response so SMTP timing/failures do
    // not disclose mailbox membership. The trusted synchronous API is retained.
    #[cfg(feature = "capabilities_integration")]
    pub(crate) async fn init_email_code_for_http(
        &self,
        email: &str,
        profile: Option<serde_json::Value>,
    ) -> Result<(), ProductOSAuthError> {
        #[cfg(feature = "outbound_messaging")]
        static DELIVERY_SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(32);
        #[cfg(feature = "outbound_messaging")]
        let slot = DELIVERY_SLOTS
            .try_acquire()
            .map_err(|_| ProductOSAuthError::RateLimited)?;
        let email = email.trim().to_ascii_lowercase();
        let result = self
            .init_ephemeral_code(&email, profile, PROVIDER_EMAIL, &self.email_code_settings)
            .await?;
        #[cfg(feature = "outbound_messaging")]
        if let Some(provider) = self.message_provider.clone() {
            let trace = self.log_trace.clone();
            let expiry = self.email_code_settings.expiry_minutes;
            tokio::spawn(async move {
                let _slot = slot;
                let delivery = provider.send(OutboundMessage::Email(EmailMessage::text(
                    email, "Your sign-in code",
                    format!("Your sign-in code is: {}\n\nIt expires in {expiry} minutes. If you did not request this, you can ignore this email.", result.code),
                )));
                if !matches!(
                    tokio::time::timeout(std::time::Duration::from_secs(30), delivery).await,
                    Ok(Ok(_))
                ) {
                    crate::events::emit_failed(&trace, "email_code_delivery", "provider_error");
                }
            });
        }
        #[cfg(not(feature = "outbound_messaging"))]
        let _ = result;
        Ok(())
    }

    pub async fn init_email_code(
        &self,
        email: &str,
        profile: Option<serde_json::Value>,
    ) -> Result<EphemeralCodeInitResult, ProductOSAuthError> {
        crate::events::observe(&self.log_trace, "email_code_delivery_flow", async {
        let email = email.trim().to_ascii_lowercase();
        let result = self
            .init_ephemeral_code(&email, profile, PROVIDER_EMAIL, &self.email_code_settings)
            .await?;
        #[cfg(feature = "outbound_messaging")]
        if let Some(provider) = &self.message_provider {
            let expiry = self.email_code_settings.expiry_minutes;
            provider
                .send(OutboundMessage::Email(EmailMessage::text(
                    email,
                    "Your sign-in code",
                    format!(
                        "Your sign-in code is: {}\n\nIt expires in {expiry} minutes. If you did not request this, you can ignore this email.",
                        result.code
                    ),
                )))
                .await
                .map_err(|_| {
                    crate::events::emit_failed(&self.log_trace, "email_code_delivery", "provider_error");
                    ProductOSAuthError::ProviderError("Sign-in email delivery failed".into())
                })?;
            crate::events::emit_completed(&self.log_trace, "email_code_delivery", "provider_accepted");
        } else {
            crate::events::emit_completed(&self.log_trace, "email_code_delivery", "delivery_not_configured");
        }
        #[cfg(not(feature = "outbound_messaging"))]
        crate::events::emit_completed(&self.log_trace, "email_code_delivery", "delivery_feature_disabled");
        Ok(result)
        }).await
    }

    pub async fn authenticate_with_email_token(
        &self,
        email: &str,
    ) -> Result<EphemeralCodeInitResult, ProductOSAuthError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.authentication.authenticate_with_email_token",
                    product_os_log_trace::spans::SpanKind::Internal,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async { self.init_email_code(email, None).await };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    pub async fn complete_authenticate_with_email_token(
        &self,
        email: &str,
        email_token: &str,
    ) -> Result<ProductOSUser, ProductOSAuthError> {
        self.complete_ephemeral_code(email, email_token, PROVIDER_EMAIL)
            .await
    }

    async fn init_ephemeral_code(
        &self,
        email: &str,
        profile: Option<serde_json::Value>,
        provider_id: &str,
        settings: &EphemeralCodeFlowSettings,
    ) -> Result<EphemeralCodeInitResult, ProductOSAuthError> {
        crate::events::observe(
            &self.log_trace,
            if provider_id == PROVIDER_EMAIL {
                "email_code_init"
            } else {
                "one_time_code_init"
            },
            async {
                settings
                    .validate(provider_id)
                    .map_err(ProductOSAuthError::ConfigError)?;
                let operation = if provider_id == PROVIDER_EMAIL {
                    "email_code_init"
                } else {
                    "one_time_code_init"
                };
                let email = email.trim().to_lowercase();
                if !self
                    .allow_auth_attempt(format!("code-init:{provider_id}:{email}"), 3, 300)
                    .await?
                {
                    crate::events::emit_rejected(&self.log_trace, operation, "rate_limited");
                    return Err(ProductOSAuthError::RateLimited);
                }
                if !self.is_email_allowed(&email) {
                    crate::events::emit_rejected(&self.log_trace, operation, "email_not_allowed");
                    return Err(ProductOSAuthError::PasswordError(
                        "Incorrect username or password".to_string(),
                    ));
                }
                if email.is_empty() {
                    crate::events::emit_rejected(&self.log_trace, operation, "email_empty");
                    return Err(ProductOSAuthError::PasswordError(
                        "Incorrect username or password".to_string(),
                    ));
                }

                let mut user_created = false;
                let mut user = match self
                    .relational_store
                    .get_one::<ProductOSUser>(&ProductOSUser::relational_query_basic(
                        product_os_store::Fields::All,
                        Some(Expression::EqualTo("email".to_string(), email.clone())),
                    ))
                    .await
                {
                    Ok(Some(user)) => user,
                    Ok(None) if settings.allow_user_creation => {
                        user_created = true;
                        let created = self
                            .create(
                                email.clone(),
                                profile.unwrap_or_else(|| serde_json::json!({})),
                                None,
                            )
                            .await?;
                        created
                    }
                    Err(error) => {
                        crate::events::emit_store_failed_at(
                            &self.log_trace,
                            operation,
                            "lookup",
                            &error,
                        );
                        return Err(ProductOSAuthError::PasswordError(
                            "Incorrect username or password".to_string(),
                        ));
                    }
                    Ok(None) => {
                        crate::events::emit_rejected(
                            &self.log_trace,
                            operation,
                            "account_creation_disabled",
                        );
                        return Err(ProductOSAuthError::PasswordError(
                            "Incorrect username or password".to_string(),
                        ));
                    }
                };

                if !user_created && matches!(user.status.status, ProductOSUserStatusType::Locked(_))
                {
                    crate::events::emit_rejected(&self.log_trace, operation, "code_account_locked");
                    return Err(ProductOSAuthError::PasswordError(
                        "Incorrect username or password".to_string(),
                    ));
                }

                let snapshot = Self::credential_snapshot(&user)?;
                let code = {
                    let mut generator = self.random_generator.0.lock();
                    generate_code(settings, &mut *generator)
                };
                let expires_at = ephemeral_expires_at(settings);
                store_ephemeral_code(&mut user, provider_id, &email, &code, expires_at).map_err(
                    |error| {
                        crate::events::emit_failed(
                            &self.log_trace,
                            operation,
                            "code_protection_failed",
                        );
                        error
                    },
                )?;

                let written = self
                    .relational_store
                    .update(&ProductOSUser::relational_update_custom(
                        Fields::SpecificString(vec![
                            "identities".into(),
                            "identity_secrets".into(),
                            "updated_at".into(),
                        ]),
                        vec![
                            Value::Json(serde_json::to_value(&user.identities).unwrap()),
                            Value::Json(serde_json::to_value(&user.identity_secrets).unwrap()),
                            Value::DateTime(user.updated_at),
                        ],
                        snapshot,
                        None,
                    ))
                    .await
                    .map_err(|error| {
                        crate::events::emit_store_failed_at(
                            &self.log_trace,
                            operation,
                            "code_update",
                            &error,
                        );
                        ProductOSAuthError::PasswordError(
                            "Incorrect username or password".to_string(),
                        )
                    })?;
                if written.rows_affected != 1 {
                    return Err(ProductOSAuthError::PasswordError(
                        "Incorrect username or password".into(),
                    ));
                }

                crate::events::emit_completed(
                    &self.log_trace,
                    operation,
                    if user_created {
                        "code_stored_new_account"
                    } else {
                        "code_stored"
                    },
                );
                Ok(EphemeralCodeInitResult {
                    code,
                    expires_at,
                    user_created,
                })
            },
        )
        .await
    }

    async fn complete_ephemeral_code(
        &self,
        email: &str,
        code: &str,
        provider_id: &str,
    ) -> Result<ProductOSUser, ProductOSAuthError> {
        crate::events::observe(
            &self.log_trace,
            if provider_id == PROVIDER_EMAIL {
                "email_code_complete"
            } else {
                "one_time_code_complete"
            },
            async {
                let operation = if provider_id == PROVIDER_EMAIL {
                    "email_code_complete"
                } else {
                    "one_time_code_complete"
                };
                let email = email.trim().to_lowercase();
                if !self
                    .allow_auth_attempt(format!("code-verify:{provider_id}:{email}"), 10, 300)
                    .await?
                {
                    crate::events::emit_rejected(&self.log_trace, operation, "rate_limited");
                    return Err(ProductOSAuthError::RateLimited);
                }
                if !self.is_email_allowed(&email) {
                    crate::events::emit_rejected(&self.log_trace, operation, "email_not_allowed");
                    return Err(ProductOSAuthError::PasswordError(
                        "Incorrect username or password".to_string(),
                    ));
                }
                let mut user = self
                    .relational_store
                    .get_one::<ProductOSUser>(&ProductOSUser::relational_query_basic(
                        product_os_store::Fields::All,
                        Some(Expression::EqualTo("email".to_string(), email)),
                    ))
                    .await
                    .map_err(|error| {
                        crate::events::emit_store_failed_at(
                            &self.log_trace,
                            operation,
                            "lookup",
                            &error,
                        );
                        ProductOSAuthError::PasswordError(
                            "Incorrect username or password".to_string(),
                        )
                    })?
                    .ok_or_else(|| {
                        crate::events::emit_rejected(&self.log_trace, operation, "account_missing");
                        ProductOSAuthError::PasswordError(
                            "Incorrect username or password".to_string(),
                        )
                    })?;

                if !can_complete_ephemeral_auth(&user) {
                    crate::events::emit_rejected(&self.log_trace, operation, "code_account_locked");
                    return Err(ProductOSAuthError::PasswordError(
                        "Incorrect username or password".to_string(),
                    ));
                }

                let snapshot = Self::credential_snapshot(&user)?;
                verify_ephemeral_diagnostic(&mut user, provider_id, code).map_err(|rejection| {
                    if rejection == crate::ephemeral_code::CodeRejection::InvalidStoredPayload {
                        crate::events::emit_failed(&self.log_trace, operation, rejection.reason());
                    } else {
                        crate::events::emit_rejected(
                            &self.log_trace,
                            operation,
                            rejection.reason(),
                        );
                    }
                    ProductOSAuthError::PasswordError("Incorrect username or password".to_string())
                })?;
                promote_after_ephemeral_complete(&mut user);

                let written = self
                    .relational_store
                    .update(&ProductOSUser::relational_update_custom(
                        Fields::SpecificString(vec![
                            "identities".into(),
                            "identity_secrets".into(),
                            "status".into(),
                            "last_login".into(),
                            "updated_at".into(),
                        ]),
                        vec![
                            Value::Json(serde_json::to_value(&user.identities).unwrap()),
                            Value::Json(serde_json::to_value(&user.identity_secrets).unwrap()),
                            Value::Json(serde_json::to_value(&user.status).unwrap()),
                            Value::DateTime(user.last_login.unwrap()),
                            Value::DateTime(user.updated_at),
                        ],
                        snapshot,
                        None,
                    ))
                    .await
                    .map_err(|error| {
                        crate::events::emit_store_failed_at(
                            &self.log_trace,
                            operation,
                            "consumption_update",
                            &error,
                        );
                        ProductOSAuthError::PasswordError(
                            "Incorrect username or password".to_string(),
                        )
                    })?;
                if written.rows_affected != 1 {
                    return Err(ProductOSAuthError::PasswordError(
                        "Incorrect username or password".into(),
                    ));
                }

                crate::events::emit_completed(
                    &self.log_trace,
                    operation,
                    "code_consumption_update_returned",
                );
                Ok(user)
            },
        )
        .await
    }

    pub async fn block(&self, user_id: Uuid) -> Result<bool, ProductOSAuthError> {
        self.set_status(
            user_id,
            "account_block",
            ProductOSUserStatusType::Locked(ProductOSLockedReason::Suspended),
        )
        .await
    }

    pub async fn unblock(&self, user_id: Uuid) -> Result<bool, ProductOSAuthError> {
        self.set_status(user_id, "account_unblock", ProductOSUserStatusType::Active)
            .await
    }

    async fn set_status(
        &self,
        user_id: Uuid,
        operation: &'static str,
        status: ProductOSUserStatusType,
    ) -> Result<bool, ProductOSAuthError> {
        crate::events::observe(&self.log_trace, operation, async {
            let started = std::time::Instant::now();
            let instruction = ProductOSUser::relational_update_custom(
                Fields::SpecificString(vec!["status".to_string()]),
                vec![Value::Json(
                    serde_json::to_value(ProductOSUserStatus { status }).map_err(|_| {
                        crate::events::emit_failed(
                            &self.log_trace,
                            operation,
                            "status_serialization_failed",
                        );
                        ProductOSAuthError::IdentityError("User update error".to_string())
                    })?,
                )],
                Expression::EqualTo("user_id".to_string(), user_id.to_string()),
                None,
            );

            let written = self
                .relational_store
                .update(&instruction)
                .await
                .map_err(|error| {
                    crate::events::emit_store_failed_at(
                        &self.log_trace,
                        operation,
                        "update",
                        &error,
                    );
                    ProductOSAuthError::IdentityError("User update error".to_string())
                })?;

            crate::events::emit_write_returned(
                &self.log_trace,
                operation,
                written.rows_affected,
                started,
            );
            Ok(true)
        })
        .await
    }

    pub async fn update_profile(
        &self,
        user_id: &Uuid,
        profile: serde_json::Value,
    ) -> Result<bool, ProductOSAuthError> {
        crate::events::observe(&self.log_trace, "profile_update", async {
            let started = std::time::Instant::now();
            let operation = "profile_update";
            let instruction = ProductOSUser::relational_update_custom(
                Fields::SpecificString(vec!["profile".to_string()]),
                vec![Value::Json(profile)],
                Expression::EqualTo("user_id".to_string(), user_id.to_string()),
                None,
            );

            let written = self
                .relational_store
                .update(&instruction)
                .await
                .map_err(|error| {
                    crate::events::emit_store_failed_at(
                        &self.log_trace,
                        operation,
                        "update",
                        &error,
                    );
                    ProductOSAuthError::IdentityError("User update error".to_string())
                })?;

            crate::events::emit_write_returned(
                &self.log_trace,
                operation,
                written.rows_affected,
                started,
            );
            Ok(true)
        })
        .await
    }

    pub async fn remove(&self, user_id: &Uuid) -> Result<bool, ProductOSAuthError> {
        crate::events::observe(&self.log_trace, "account_remove", async {
            let started = std::time::Instant::now();
            let operation = "account_remove";
            let written = self
                .relational_store
                .delete(&ProductOSUser::relational_delete(
                    Expression::EqualTo("user_id".to_string(), user_id.to_string()),
                    None,
                ))
                .await
                .map_err(|error| {
                    crate::events::emit_store_failed_at(
                        &self.log_trace,
                        operation,
                        "delete",
                        &error,
                    );
                    ProductOSAuthError::IdentityError("User delete error".to_string())
                })?;

            crate::events::emit_write_returned(
                &self.log_trace,
                operation,
                written.rows_affected,
                started,
            );
            Ok(true)
        })
        .await
    }

    pub async fn deauthenticate(
        &self,
        user_id: &Uuid,
        token: Option<String>,
    ) -> Result<bool, ProductOSAuthError> {
        crate::events::observe(&self.log_trace, "logout", async {
            let started = std::time::Instant::now();
            let mut user = self.get(user_id).await?;
            let snapshot = Self::session_snapshot(&user)?;

            match token {
                Some(t) => {
                    let token_binary = session_token_digest(&t);
                    let position = user.sessions.iter().position(|s| *s == token_binary);
                    if let Some(pos) = position {
                        user.sessions.remove(pos);
                        let written = self
                            .relational_store
                            .update(&ProductOSUser::relational_update_custom(
                                Fields::SpecificString(vec!["sessions".into()]),
                                vec![Value::Json(serde_json::to_value(&user.sessions).unwrap())],
                                snapshot,
                                None,
                            ))
                            .await
                            .map_err(|error| {
                                crate::events::emit_store_failed_at(
                                    &self.log_trace,
                                    "logout_one",
                                    "session_update",
                                    &error,
                                );
                                ProductOSAuthError::StorageError(
                                    "Failed to deauthenticate user".to_string(),
                                )
                            })?;
                        if written.rows_affected != 1 {
                            return Err(ProductOSAuthError::StorageError(
                                "Concurrent session change; retry logout".into(),
                            ));
                        }
                        crate::events::emit_write_returned(
                            &self.log_trace,
                            "logout_one",
                            written.rows_affected,
                            started,
                        );
                    } else {
                        crate::events::emit_rejected(
                            &self.log_trace,
                            "logout_one",
                            "session_missing",
                        );
                        return Err(ProductOSAuthError::IdentityError(
                            "Failed to deauthenticate user".to_string(),
                        ));
                    }
                }
                None => {
                    user.sessions.clear();
                    let written = self
                        .relational_store
                        .update(&ProductOSUser::relational_update_custom(
                            Fields::SpecificString(vec!["sessions".into()]),
                            vec![Value::Json(serde_json::to_value(&user.sessions).unwrap())],
                            snapshot,
                            None,
                        ))
                        .await
                        .map_err(|error| {
                            crate::events::emit_store_failed_at(
                                &self.log_trace,
                                "logout_all",
                                "session_update",
                                &error,
                            );
                            ProductOSAuthError::StorageError(
                                "Failed to deauthenticate user".to_string(),
                            )
                        })?;
                    if written.rows_affected != 1 {
                        return Err(ProductOSAuthError::StorageError(
                            "Concurrent session change; retry logout".into(),
                        ));
                    }
                    crate::events::emit_write_returned(
                        &self.log_trace,
                        "logout_all",
                        written.rows_affected,
                        started,
                    );
                }
            }

            // Access tokens issued here are revoked by removing their local
            // session digests. No service credential is sent to an issuer.
            Ok(true)
        })
        .await
    }

    async fn get(&self, user_id: &Uuid) -> Result<ProductOSUser, ProductOSAuthError> {
        self.relational_store
            .get_one::<ProductOSUser>(&ProductOSUser::relational_query_basic(
                product_os_store::Fields::All,
                Some(Expression::EqualTo(
                    "user_id".to_string(),
                    user_id.to_string(),
                )),
            ))
            .await
            .map_err(|error| {
                crate::events::emit_store_failed_at(
                    &self.log_trace,
                    "account_get",
                    "lookup",
                    &error,
                );
                ProductOSAuthError::IdentityError("Problem retrieving user".to_string())
            })?
            .ok_or_else(|| {
                crate::events::emit_rejected(&self.log_trace, "account_get", "account_missing");
                ProductOSAuthError::IdentityError("Problem retrieving user".to_string())
            })
    }

    #[cfg(feature = "issue_token")]
    pub async fn verify_authentication(
        &self,
        token: &str,
        scopes_to_verify: Option<String>,
    ) -> Result<HashMap<String, serde_json::Value>, ProductOSAuthError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.authentication.verify_authentication",
                    product_os_log_trace::spans::SpanKind::Internal,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            crate::events::observe(
                &self.log_trace,
                "token_verify",
                self.verify_authentication_inner(token, scopes_to_verify),
            )
            .await
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    #[cfg(feature = "issue_token")]
    async fn verify_authentication_inner(
        &self,
        token: &str,
        scopes_to_verify: Option<String>,
    ) -> Result<HashMap<String, serde_json::Value>, ProductOSAuthError> {
        let invalid = || ProductOSAuthError::IdentityError("Invalid token".into());
        let private_key = self
            .token_signing_private_key
            .as_deref()
            .ok_or_else(invalid)?;
        let public_key =
            product_os_security::keys::get_public_key(private_key).map_err(|_| invalid())?;
        let claims: serde_json::Value = product_os_security::quantum_jwt::verify(
            token,
            &public_key,
            Some(&self.token_signing_key_id),
            Utc::now().timestamp(),
        )
        .map_err(|_| invalid())?;
        if self.audience.is_empty()
            || claims.get("token_use").and_then(|v| v.as_str()) != Some("access")
            || claims.get("iss").and_then(|v| v.as_str()) != Some(self.token_issuer.as_str())
            || claims.get("aud").and_then(|v| v.as_str()) != Some(self.audience.as_str())
            || claims.get("client_id").and_then(|v| v.as_str()) != Some(self.client_id.as_str())
        {
            return Err(invalid());
        }
        let expires_at = claims
            .get("exp")
            .and_then(|v| v.as_i64())
            .ok_or_else(invalid)?;
        let scope = claims
            .get("scope")
            .and_then(|v| v.as_str())
            .ok_or_else(invalid)?;
        if scope != self.user_access_scope {
            return Err(invalid());
        }
        if let Some(requested) = scopes_to_verify {
            let granted: std::collections::HashSet<_> = scope.split_ascii_whitespace().collect();
            if requested
                .split_ascii_whitespace()
                .any(|required| !granted.contains(required))
            {
                return Err(invalid());
            }
        }
        let user_id = claims
            .get("sub")
            .and_then(|v| v.as_str())
            .and_then(|v| Uuid::parse_str(v).ok())
            .ok_or_else(invalid)?;
        let user = self.get(&user_id).await?;
        let digest = session_token_digest(token);
        if !user.can_login()
            || !self.is_email_allowed(user.get_email())
            || !user.sessions.iter().any(|stored| stored == &digest)
        {
            return Err(invalid());
        }

        let mut token_map = HashMap::new();
        token_map.insert(
            "subject".to_string(),
            serde_json::Value::String(user.user_id.to_string()),
        );
        token_map.insert(
            "scope".to_string(),
            serde_json::Value::String(scope.to_string()),
        );
        token_map.insert("expires".to_string(), serde_json::Value::from(expires_at));
        token_map.insert("valid".to_string(), serde_json::Value::Bool(true));
        crate::events::emit_completed(&self.log_trace, "token_verify", "token_verified");
        Ok(token_map)
    }

    #[cfg(feature = "issue_token")]
    pub(crate) async fn issue_session_token(
        &self,
        user: ProductOSUser,
    ) -> Result<(ProductOSUser, String), ProductOSAuthError> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.authentication.issue_session_token",
                    product_os_log_trace::spans::SpanKind::Internal,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            crate::events::observe(
                &self.log_trace,
                "token_issue",
                self.issue_session_token_inner(user),
            )
            .await
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    #[cfg(feature = "issue_token")]
    async fn issue_session_token_inner(
        &self,
        user: ProductOSUser,
    ) -> Result<(ProductOSUser, String), ProductOSAuthError> {
        if !user.can_login() || !self.is_email_allowed(user.get_email()) || self.audience.is_empty()
        {
            return Err(ProductOSAuthError::IdentityError(
                "Cannot issue access token".into(),
            ));
        }
        let key = self.token_signing_private_key.as_deref().ok_or_else(|| {
            ProductOSAuthError::IdentityError("Token signing key is not configured".into())
        })?;
        let now = Utc::now().timestamp();
        let claims = serde_json::json!({
            "token_use": "access",
            "iss": self.token_issuer,
            "aud": self.audience,
            "client_id": self.client_id,
            "sub": user.user_id.to_string(),
            "scope": self.user_access_scope,
            "iat": now,
            "exp": now + i64::from(self.token_lifetime),
            "jti": Uuid::new_v4().to_string()
        });
        let token =
            product_os_security::quantum_jwt::sign(&claims, Some(&self.token_signing_key_id), key)
                .map_err(|_| {
                    ProductOSAuthError::IdentityError("Failed to sign access token".into())
                })?;
        self.store_session_token(user, &token).await
    }

    #[cfg(feature = "issue_token")]
    async fn store_session_token(
        &self,
        mut user: ProductOSUser,
        token: &str,
    ) -> Result<(ProductOSUser, String), ProductOSAuthError> {
        let snapshot = Self::session_snapshot(&user)?;
        user.sessions.push(session_token_digest(token));
        let started = std::time::Instant::now();

        let written = self
            .relational_store
            .update(&ProductOSUser::relational_update_custom(
                Fields::SpecificString(vec!["sessions".into()]),
                vec![Value::Json(serde_json::to_value(&user.sessions).unwrap())],
                snapshot,
                None,
            ))
            .await
            .map_err(|error| {
                crate::events::emit_store_failed_at(
                    &self.log_trace,
                    "token_issue",
                    "session_update",
                    &error,
                );
                ProductOSAuthError::StorageError("Failed to update user session".to_string())
            })?;

        crate::events::emit_write_returned(
            &self.log_trace,
            "token_issue",
            written.rows_affected,
            started,
        );
        if written.rows_affected != 1 {
            crate::events::emit_failed(&self.log_trace, "token_issue", "issuer_session_conflict");
            return Err(ProductOSAuthError::StorageError(
                "Concurrent account change; retry login".into(),
            ));
        }
        crate::events::emit_completed(&self.log_trace, "token_issue", "token_issue_stored");
        Ok((user, token.to_string()))
    }
}

#[cfg(all(test, feature = "sqlite_relational_store"))]
mod security_tests {
    use super::*;
    use product_os_store::{Action, RelationalKind, RelationalStore};

    #[cfg(feature = "issue_token")]
    #[tokio::test]
    async fn user_access_tokens_are_scoped_unique_and_revocable() {
        use base64::Engine as _;
        let mut store = ProductOSRelationalStore::try_new(&RelationalStore {
            enabled: true,
            kind: RelationalKind::Sqlite,
            db_name: ":memory:".into(),
            ..Default::default()
        })
        .unwrap();
        store.connect().await.unwrap();
        let store = Arc::new(store);
        let mut config = Authentication::default();
        config.app_id = "test".into();
        config.client_id = "client".into();
        config.audience = "user-api".into();
        config.default_scope = "service:admin".into();
        config.user_access_scopes = vec!["user:read".into()];
        config.token_signing_key_id = "test-key".into();
        let key = product_os_security::keys::generate_public_private_keys().unwrap();
        config.token_signing_private_key = base64::engine::general_purpose::STANDARD.encode(&key);
        let auth = Arc::new(ProductOSAuthentication::new(
            &config,
            store.clone(),
            None,
            String::new(),
        ));
        crate::setup_auth_store(store.clone(), Default::default(), auth.clone())
            .await
            .unwrap();
        let mut user = ProductOSUser::new(
            "user@example.test".into(),
            String::new(),
            serde_json::json!({}),
        );
        user.status.status = ProductOSUserStatusType::Provisioned;
        store.insert(&user.relational_insert()).await.unwrap();
        let (_, token) = auth
            .issue_session_token(auth.get(&user.user_id).await.unwrap())
            .await
            .unwrap();
        let (_, second) = auth
            .issue_session_token(auth.get(&user.user_id).await.unwrap())
            .await
            .unwrap();
        assert_ne!(token, second);
        assert!(auth
            .verify_authentication(&token, Some("user:read".into()))
            .await
            .is_ok());
        assert!(auth
            .verify_authentication(&token, Some("service:admin".into()))
            .await
            .is_err());
        auth.deauthenticate(&user.user_id, Some(token.clone()))
            .await
            .unwrap();
        assert!(auth.verify_authentication(&token, None).await.is_err());
        assert!(auth.verify_authentication(&second, None).await.is_ok());
    }

    #[tokio::test]
    async fn credential_consumption_rejects_stale_snapshots_and_account_locks() {
        let mut store = ProductOSRelationalStore::try_new(&RelationalStore {
            enabled: true,
            kind: RelationalKind::Sqlite,
            db_name: ":memory:".into(),
            ..Default::default()
        })
        .unwrap();
        store.connect().await.unwrap();
        store
            .create(&ProductOSUser::default().relational_create(
                None,
                Some(vec![Action::DoNothingIfExists]),
                None,
            ))
            .await
            .unwrap();
        let mut user = ProductOSUser::new(
            "race@example.test".into(),
            serde_json::json!({"code_hash": [1, 2], "expires_at": "future"}).to_string(),
            serde_json::json!({}),
        );
        store_ephemeral_code(
            &mut user,
            PROVIDER_EMAIL,
            "race@example.test",
            "test-secret",
            Utc::now() + chrono::Duration::minutes(5),
        )
        .unwrap();
        store.insert(&user.relational_insert()).await.unwrap();
        let first = ProductOSAuthentication::credential_snapshot(&user).unwrap();
        let concurrent = ProductOSAuthentication::credential_snapshot(&user).unwrap();
        verify_ephemeral_diagnostic(&mut user, PROVIDER_EMAIL, "test-secret").unwrap();
        let consume = |snapshot| {
            ProductOSUser::relational_update_custom(
                Fields::SpecificString(vec!["identity_secrets".into()]),
                vec![Value::Json(
                    serde_json::to_value(&user.identity_secrets).unwrap(),
                )],
                snapshot,
                None,
            )
        };
        assert_eq!(
            store.update(&consume(first)).await.unwrap().rows_affected,
            1
        );
        assert_eq!(
            store
                .update(&consume(concurrent))
                .await
                .unwrap()
                .rows_affected,
            0
        );
        let before_lock = ProductOSAuthentication::credential_snapshot(&user).unwrap();
        store
            .update(&ProductOSUser::relational_update_custom(
                Fields::SpecificString(vec!["status".into()]),
                vec![Value::Json(
                    serde_json::to_value(ProductOSUserStatus {
                        status: ProductOSUserStatusType::Locked(ProductOSLockedReason::Suspended),
                    })
                    .unwrap(),
                )],
                Expression::EqualTo("user_id".into(), user.user_id.to_string()),
                None,
            ))
            .await
            .unwrap();
        assert_eq!(
            store
                .update(&consume(before_lock))
                .await
                .unwrap()
                .rows_affected,
            0
        );
    }
}

#[cfg(all(
    test,
    feature = "capabilities_integration",
    feature = "postgres_relational_store"
))]
mod postgres_security_tests {
    use super::*;
    use product_os_store::{RelationalKind, RelationalStore};
    #[tokio::test]
    #[ignore = "requires isolated PRODUCT_OS_TEST_POSTGRES_URL"]
    async fn postgres_cross_instance_code_replay_and_shared_quotas() {
        let url =
            std::env::var("PRODUCT_OS_TEST_POSTGRES_URL").expect("isolated test database URL");
        let mut config = Authentication::default();
        config.app_id = Uuid::new_v4().to_string();
        config.one_time_code.allow_user_creation = true;
        let mut services = Vec::new();
        let mut stores = Vec::new();
        for _ in 0..2 {
            let mut store = ProductOSRelationalStore::try_new(&RelationalStore {
                enabled: true,
                kind: RelationalKind::Postgres,
                connection_url: Some(url.clone()),
                pool_size: 8,
                ..Default::default()
            })
            .unwrap();
            store.connect().await.unwrap();
            let store = Arc::new(store);
            let service = Arc::new(ProductOSAuthentication::new(
                &config,
                store.clone(),
                #[cfg(any(feature = "issue_token", feature = "authentication_layer"))]
                None,
                #[cfg(feature = "issue_token")]
                String::new(),
            ));
            crate::setup_auth_store(store.clone(), Default::default(), service.clone())
                .await
                .unwrap();
            stores.push(store);
            services.push(service);
        }
        let email = format!("{}@example.test", Uuid::new_v4());
        let code = services[0]
            .init_one_time_code(&email, None)
            .await
            .unwrap()
            .code;
        let mut loaded = stores[0]
            .get_one::<ProductOSUser>(&ProductOSUser::relational_query_basic(
                Fields::All,
                Some(Expression::EqualTo("email".into(), email.clone())),
            ))
            .await
            .unwrap()
            .expect("created user is readable");
        assert!(
            can_complete_ephemeral_auth(&loaded),
            "created account permits completion"
        );
        verify_ephemeral_diagnostic(&mut loaded, PROVIDER_ONE_TIME_CODE, &code)
            .expect("persisted code verifies before racing");
        let barrier = Arc::new(tokio::sync::Barrier::new(8));
        let mut tasks = tokio::task::JoinSet::new();
        for index in 0..8 {
            let service = services[index % 2].clone();
            let (email, code, barrier) = (email.clone(), code.clone(), barrier.clone());
            tasks.spawn(async move {
                barrier.wait().await;
                service.complete_one_time_code(&email, &code).await.is_ok()
            });
        }
        let mut successes = 0;
        while let Some(result) = tasks.join_next().await {
            successes += usize::from(result.unwrap());
        }
        assert_eq!(
            successes, 1,
            "one code must grant exactly one login across instances"
        );
        let scope = Uuid::new_v4().to_string();
        let mut tasks = tokio::task::JoinSet::new();
        for index in 0..16 {
            let (store, scope) = (stores[index % 2].clone(), scope.clone());
            tasks.spawn(async move {
                crate::rate_limit::allow_attempt(
                    &store,
                    &AtomicI64::new(Utc::now().timestamp()),
                    &scope,
                    5,
                    60,
                )
                .await
                .unwrap()
            });
        }
        let mut admitted = 0;
        while let Some(result) = tasks.join_next().await {
            admitted += usize::from(result.unwrap());
        }
        assert_eq!(admitted, 5);
    }
}
