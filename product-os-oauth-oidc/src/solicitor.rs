use crate::response::{OAuthResponse, WebError};
use crate::OIDCTransactionMethod::AuthorizationCode;
use crate::{ApprovedGrant, Duration};
use chrono::{DateTime, Utc};
use oxide_auth::code_grant::extensions::Pkce;
use oxide_auth::endpoint::{OwnerConsent, PreGrant, Scope};
use oxide_auth::primitives::grant::{Extensions, Grant, Value};
use oxide_auth::primitives::registrar::{RegisteredUrl, RegistrarError};
use parking_lot::Mutex;
use product_os_security::RandomGeneratorTemplate;
use std::fmt::Debug;
use std::str::FromStr;
use std::sync::Arc;
use url::Url;
use uuid::Uuid;

use product_os_store::{Expression, ProductOSRelationalObject, ProductOSRelationalStore};
use product_os_store_macros::{do_not_pluralize, ProductOSRelational};

pub enum OIDCTransactionMethod {
    AuthorizationCode(Option<String>),
    AuthorizationCodePKCE(Option<String>, Pkce, Option<Value>, String),
    AuthorizationDeviceCode(String, String),
}

pub enum OIDCTransactionState {
    Pending,
    Authorized,
    Denied,
}

// Behaves like Solicitation
pub struct OIDCTransaction {
    pub identifier: String,
    pub method: OIDCTransactionMethod,
    pub audience: String,
    pub pre_grant: PreGrant,
    pub scope: Scope,
    pub status: OIDCTransactionState,
    pub until: chrono::DateTime<chrono::Utc>,
    pub nonce: Option<String>,
}

impl OIDCTransaction {
    pub fn new(
        identifier: String,
        method: Option<OIDCTransactionMethod>,
        pre_grant: PreGrant,
        audience: Option<String>,
        duration: Duration,
        nonce: Option<String>,
    ) -> Self {
        let chosen_method = match method {
            Some(m) => m,
            None => AuthorizationCode(None),
        };

        Self {
            identifier,
            method: chosen_method,
            audience: match audience {
                Some(a) => a,
                None => pre_grant
                    .redirect_uri
                    .to_owned()
                    .to_url()
                    .origin()
                    .unicode_serialization(),
            },
            pre_grant,
            status: OIDCTransactionState::Pending,
            scope: Scope::from_str("none").unwrap(),
            until: chrono::Utc::now() + duration,
            nonce,
        }
    }
}

#[derive(Debug, ProductOSRelational)]
#[do_not_pluralize]
pub struct ProductOSOIDCTransactionStore {
    pub identifier: String,
    pub state: Option<String>,
    pub challenge: Option<String>,
    pub challenge_method: Option<String>,
    pub method: i16,
    pub audience: String,
    pub scope: String,
    pub status: i16,
    pub until: DateTime<Utc>,
    pub nonce: Option<String>,
    pub pre_grant_client_id: String,
    pub pre_grant_scope: String,
    pub pre_grant_redirect_uri: String,
}

impl Default for ProductOSOIDCTransactionStore {
    fn default() -> Self {
        Self {
            identifier: "".to_string(),
            state: None,
            challenge: None,
            challenge_method: None,
            method: 0,
            audience: "".to_string(),
            scope: "".to_string(),
            status: 2,
            until: chrono::Utc::now(),
            nonce: None,
            pre_grant_client_id: "".to_string(),
            pre_grant_scope: "".to_string(),
            pre_grant_redirect_uri: "".to_string(),
        }
    }
}

impl ProductOSOIDCTransactionStore {
    pub fn from(transaction: &OIDCTransaction) -> Self {
        let mut identifier = transaction.identifier.to_owned();
        let mut state = None;
        let mut challenge = None;

        let (method, challenge_method) = match &transaction.method {
            OIDCTransactionMethod::AuthorizationCode(s) => {
                state = match s {
                    None => None,
                    Some(s) => Some(s.to_string()),
                };
                (0, None)
            }
            OIDCTransactionMethod::AuthorizationCodePKCE(s, _, c, cm) => {
                state = match s {
                    None => None,
                    Some(s) => Some(s.to_string()),
                };

                let challenge_method = Some(cm.to_owned());
                match c {
                    None => (),
                    Some(cha) => match cha {
                        Value::Public(public) => match public {
                            None => (),
                            Some(ch) => challenge = Some(ch.to_string()),
                        },
                        Value::Private(private) => match private {
                            None => (),
                            Some(ch) => challenge = Some(ch.to_string()),
                        },
                    },
                };
                (1, challenge_method)
            }
            OIDCTransactionMethod::AuthorizationDeviceCode(device_code, user_code) => {
                identifier = device_code.to_string();
                challenge = Some(user_code.to_string());
                (2, None)
            }
        };

        Self {
            identifier,
            state,
            challenge,
            method,
            challenge_method,
            audience: transaction.audience.to_owned(),
            scope: transaction.scope.to_string(),
            status: match transaction.status {
                OIDCTransactionState::Denied => 0,
                OIDCTransactionState::Authorized => 1,
                OIDCTransactionState::Pending => 2,
            },
            until: transaction.until.to_owned(),
            nonce: transaction.nonce.to_owned(),
            pre_grant_client_id: transaction.pre_grant.client_id.to_owned(),
            pre_grant_scope: transaction.pre_grant.scope.to_string(),
            pre_grant_redirect_uri: transaction.pre_grant.redirect_uri.to_string(),
        }
    }

    pub fn to_oidc_transaction(&self) -> OIDCTransaction {
        let method = match self.method {
            0 => match self.state {
                None => OIDCTransactionMethod::AuthorizationCode(None),
                Some(_) => OIDCTransactionMethod::AuthorizationCode(self.state.to_owned()),
            },
            1 => {
                let mut extensions = Extensions::new();
                let pkce = Pkce::required();
                extensions.set(&pkce, Value::Private(self.challenge.to_owned()));
                let pkce_challenge = extensions.remove(&pkce);
                OIDCTransactionMethod::AuthorizationCodePKCE(
                    self.state.to_owned(),
                    pkce,
                    pkce_challenge,
                    self.challenge_method.as_ref().unwrap().to_string(),
                )
            }
            2 => OIDCTransactionMethod::AuthorizationDeviceCode(
                self.identifier.clone(),
                self.challenge.clone().unwrap_or_default(),
            ),
            _ => panic!("Invalid transaction type provided"),
        };

        OIDCTransaction {
            identifier: self.identifier.to_owned(),
            method,
            audience: self.audience.to_owned(),
            pre_grant: PreGrant {
                client_id: self.pre_grant_client_id.to_owned(),
                redirect_uri: RegisteredUrl::from(
                    Url::from_str(self.pre_grant_redirect_uri.as_str()).unwrap(),
                ),
                scope: Scope::from_str(self.pre_grant_scope.as_str()).unwrap(),
            },
            scope: Scope::from_str(self.scope.as_str()).unwrap(),
            status: match self.status {
                1 => OIDCTransactionState::Authorized,
                2 => OIDCTransactionState::Pending,
                _ => OIDCTransactionState::Denied,
            },
            until: self.until.to_owned(),
            nonce: self.nonce.to_owned(),
        }
    }
}

#[derive(Clone)]
pub struct ProductOSOIDCSolicitor {
    random_generator: Arc<Mutex<product_os_security::RandomGenerator>>,

    store: Arc<ProductOSRelationalStore>,
}

impl ProductOSOIDCSolicitor {
    pub fn new(relational_store: Arc<ProductOSRelationalStore>) -> Self {
        Self {
            random_generator: Arc::new(Mutex::new(product_os_security::RandomGenerator::new(None))),
            store: relational_store,
        }
    }

    pub async fn generate_transaction(
        &self,
        mut method: OIDCTransactionMethod,
        pre_grant: PreGrant,
        audience: String,
        duration: Duration,
        nonce: Option<String>,
    ) -> Option<OIDCTransaction> {
        let transaction_id = match method {
            AuthorizationCode(_) | OIDCTransactionMethod::AuthorizationCodePKCE(_, _, _, _) => {
                let generator_unlocked = self.random_generator.clone();
                let mut generator = generator_unlocked.lock();
                generator.get_random_string(16)
            }
            OIDCTransactionMethod::AuthorizationDeviceCode(_, _) => {
                let generator_unlocked = self.random_generator.clone();
                let mut generator = generator_unlocked.lock();

                let device_code = generator.get_random_string(32);

                let mut user_code = generator.get_random_string(4).to_uppercase();
                user_code.push_str("-");
                let user_code_2 = generator.get_random_string(4).to_uppercase();
                user_code.push_str(user_code_2.as_str());

                method = OIDCTransactionMethod::AuthorizationDeviceCode(
                    device_code.to_owned(),
                    user_code,
                );
                device_code
            }
        };

        let transaction = OIDCTransaction::new(
            transaction_id.to_owned(),
            Some(method),
            pre_grant,
            Some(audience),
            duration,
            nonce,
        );

        match self
            .store
            .insert(&ProductOSOIDCTransactionStore::from(&transaction).relational_insert())
            .await
        {
            Ok(_) => Some(transaction),
            Err(_) => None,
        }
    }

    pub async fn verify_transaction(
        &self,
        transaction_id: &String,
        decision: &String,
        state: Option<String>,
        challenge: Option<String>,
    ) -> Result<OIDCTransaction, WebError> {
        match self
            .store
            .get_one::<ProductOSOIDCTransactionStore>(
                &ProductOSOIDCTransactionStore::relational_query_basic(
                    product_os_store::Fields::All,
                    Some(product_os_store::Expression::EqualTo(
                        "identifier".to_string(),
                        transaction_id.to_string(),
                    )),
                ),
            )
            .await
        {
            Ok(res) => match res {
                None => Err(WebError::Authorization),
                Some(transaction_stored) => {
                    let mut transaction = transaction_stored.to_oidc_transaction();
                    if transaction.until <= Utc::now()
                        || !matches!(transaction.status, OIDCTransactionState::Pending)
                    {
                        let _ = self
                            .store
                            .delete(&ProductOSOIDCTransactionStore::relational_delete(
                                Expression::And(
                                    Box::new(Expression::EqualTo(
                                        "identifier".to_string(),
                                        transaction_stored.identifier.clone(),
                                    )),
                                    Box::new(Expression::LessThanEqualTo(
                                        "until".to_string(),
                                        Utc::now().to_rfc3339(),
                                    )),
                                ),
                                None,
                            ))
                            .await;
                        return Err(WebError::Authorization);
                    }

                    match self
                        .check_consent(&transaction, decision, state, challenge)
                        .await
                    {
                        OwnerConsent::Authorized(_) => {
                            transaction.status = OIDCTransactionState::Authorized;
                            match self
                                .store
                                .delete(&ProductOSOIDCTransactionStore::relational_delete(
                                    Expression::And(
                                        Box::new(Expression::EqualTo(
                                            "identifier".to_string(),
                                            transaction_stored.identifier.to_owned(),
                                        )),
                                        Box::new(Expression::And(
                                            Box::new(Expression::EqualTo(
                                                "status".to_string(),
                                                "2".to_string(),
                                            )),
                                            Box::new(Expression::GreaterThan(
                                                "until".to_string(),
                                                Utc::now().to_rfc3339(),
                                            )),
                                        )),
                                    ),
                                    None,
                                ))
                                .await
                            {
                                Ok(result) if result.rows_affected == 1 => Ok(transaction),
                                Err(_) => Err(WebError::Authorization),
                                _ => Err(WebError::Authorization),
                            }
                        }
                        OwnerConsent::InProgress(_) => {
                            transaction.status = OIDCTransactionState::Pending;
                            Ok(transaction)
                        }
                        OwnerConsent::Denied => {
                            match self
                                .store
                                .delete(&ProductOSOIDCTransactionStore::relational_delete(
                                    Expression::And(
                                        Box::new(Expression::EqualTo(
                                            "identifier".to_string(),
                                            transaction_stored.identifier.to_owned(),
                                        )),
                                        Box::new(Expression::And(
                                            Box::new(Expression::EqualTo(
                                                "status".to_string(),
                                                "2".to_string(),
                                            )),
                                            Box::new(Expression::GreaterThan(
                                                "until".to_string(),
                                                Utc::now().to_rfc3339(),
                                            )),
                                        )),
                                    ),
                                    None,
                                ))
                                .await
                            {
                                Ok(result) if result.rows_affected == 1 => Ok(transaction),
                                Err(_) => Err(WebError::Authorization),
                                _ => Err(WebError::Authorization),
                            }
                        }
                        OwnerConsent::Error(e) => Err(e),
                    }
                }
            },
            Err(_) => Err(WebError::Authorization),
        }
    }

    pub async fn get_transaction(
        &self,
        transaction_id: &str,
    ) -> Result<Option<OIDCTransaction>, WebError> {
        self.store
            .get_one::<ProductOSOIDCTransactionStore>(
                &ProductOSOIDCTransactionStore::relational_query_basic(
                    product_os_store::Fields::All,
                    Some(product_os_store::Expression::EqualTo(
                        "identifier".to_string(),
                        transaction_id.to_string(),
                    )),
                ),
            )
            .await
            .map(|record| record.map(|record| record.to_oidc_transaction()))
            .map_err(|_| WebError::Authorization)
    }

    pub async fn find_device_transaction(
        &self,
        user_code: &str,
    ) -> Result<Option<String>, WebError> {
        let normalized = user_code.trim().to_ascii_uppercase();
        let record = self
            .store
            .get_one::<ProductOSOIDCTransactionStore>(
                &ProductOSOIDCTransactionStore::relational_query_basic(
                    product_os_store::Fields::All,
                    Some(Expression::And(
                        Box::new(Expression::EqualTo("challenge".to_string(), normalized)),
                        Box::new(Expression::And(
                            Box::new(Expression::EqualTo("method".to_string(), "2".to_string())),
                            Box::new(Expression::GreaterThan(
                                "until".to_string(),
                                Utc::now().to_rfc3339(),
                            )),
                        )),
                    )),
                ),
            )
            .await
            .map_err(|_| WebError::Authorization)?;
        Ok(record.map(|record| record.identifier))
    }

    pub async fn grant(
        &self,
        transaction: &OIDCTransaction,
        subject: Option<Uuid>,
        grant_lifetime: Duration,
        extensions: Option<Extensions>,
    ) -> Result<ApprovedGrant, RegistrarError> {
        let owner = transaction.identifier.to_owned();

        Ok(ApprovedGrant::new(
            Grant {
                owner_id: owner,
                client_id: transaction.pre_grant.client_id.to_owned(),
                scope: transaction.pre_grant.scope.to_owned(),
                redirect_uri: transaction.pre_grant.redirect_uri.to_url(),
                until: chrono::Utc::now() + grant_lifetime,
                extensions: match extensions {
                    None => Extensions::new(),
                    Some(exts) => exts,
                },
            },
            subject,
            transaction.audience.to_owned(),
            None,
            transaction.nonce.to_owned(),
            None,
        ))
    }

    pub async fn simple_grant(
        &self,
        client_id: String,
        subject: Option<Uuid>,
        audience: String,
        scope: Scope,
        grant_lifetime: Duration,
    ) -> Result<ApprovedGrant, RegistrarError> {
        Ok(ApprovedGrant::new(
            Grant {
                owner_id: "".to_string(),
                client_id: client_id.to_owned(),
                scope,
                // Client-credentials has no redirect URI. The grant model
                // requires one, so keep a stable absolute internal value;
                // `audience` is an OAuth audience and need not be a URL.
                redirect_uri: Url::parse("https://product-os.invalid/client-credentials")
                    .expect("static client-credentials redirect URI is valid"),
                until: chrono::Utc::now() + grant_lifetime,
                extensions: Extensions::new(),
            },
            subject,
            audience,
            None,
            None,
            None,
        ))
    }

    pub async fn check_consent(
        &self,
        transaction: &OIDCTransaction,
        decision: &String,
        state: Option<String>,
        challenge: Option<String>,
    ) -> OwnerConsent<OAuthResponse> {
        match &transaction.method {
            OIDCTransactionMethod::AuthorizationDeviceCode(_, user_code) => {
                if challenge.is_some() && challenge.unwrap().eq(user_code) {
                    match decision.as_str() {
                        "approve" => OwnerConsent::Authorized("No state provided".to_string()),
                        "deny" => OwnerConsent::Denied,
                        _ => OwnerConsent::InProgress(OAuthResponse::default()),
                    }
                } else {
                    OwnerConsent::InProgress(OAuthResponse::default())
                }
            }
            OIDCTransactionMethod::AuthorizationCode(stored_state)
            | OIDCTransactionMethod::AuthorizationCodePKCE(stored_state, _, _, _) => {
                match stored_state {
                    None => {
                        if state.is_some() && state.unwrap().eq("") {
                            match decision.as_str() {
                                "approve" => {
                                    OwnerConsent::Authorized("No state provided".to_string())
                                }
                                "deny" => OwnerConsent::Denied,
                                _ => OwnerConsent::Error(WebError::Body),
                            }
                        } else {
                            OwnerConsent::Denied
                        }
                    }
                    Some(ss) => {
                        if state.is_some() && state.unwrap().eq(ss) {
                            match decision.as_str() {
                                "approve" => {
                                    OwnerConsent::Authorized("No state provided".to_string())
                                }
                                "deny" => OwnerConsent::Denied,
                                _ => OwnerConsent::Error(WebError::Body),
                            }
                        } else {
                            OwnerConsent::Denied
                        }
                    }
                }
            }
        }
    }
}
