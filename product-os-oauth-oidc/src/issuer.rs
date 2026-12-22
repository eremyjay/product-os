use std::collections::HashMap;
use std::str::FromStr;

use oxide_auth::primitives::grant::Grant;
use oxide_auth::primitives::issuer::{IssuedToken, RefreshedToken, TokenType};

use chrono::{DateTime, Utc};
use oxide_auth::endpoint::Scope;
use product_os_security::RandomGeneratorTemplate;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use uuid::Uuid;

use crate::{ApprovedGrant, ProductOSOIDC2Client};
use product_os_store::{
    Expression, ProductOSRelationalObject, ProductOSRelationalStorageType, ProductOSRelationalStore,
};
use product_os_store_macros::{do_not_pluralize, ProductOSRelational};

pub(crate) fn token_digest(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    let mut encoded = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(encoded, "{byte:02x}");
    }
    encoded
}

/// Compare scope tokens without depending on their display order.
pub(crate) fn scope_matches(value: &str, expected: &Scope) -> bool {
    Scope::from_str(value).is_ok_and(|scope| &scope == expected)
}

fn sql_literal(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn is_token_digest(value: &str) -> bool {
    value.len() == 64 && value.as_bytes().iter().all(u8::is_ascii_hexdigit)
}

/// Invalidate and remove legacy rows that still contain reusable bearer
/// credentials instead of their SHA-256 lookup digests.
pub(crate) async fn remove_legacy_token_rows(
    store: &Arc<ProductOSRelationalStore>,
) -> Result<(), product_os_store::ProductOSStoreError> {
    let rows = store
        .get_all::<ProductOSOIDCTokenStore>(&ProductOSOIDCTokenStore::relational_query_basic(
            product_os_store::Fields::All,
            None,
        ))
        .await?;
    for row in rows {
        let access_is_digest = is_token_digest(&row.access);
        let refresh_is_digest = row.refresh.as_deref().map_or(true, is_token_digest);
        let refresh_has_expiry = row.refresh.is_none() || row.refresh_until.is_some();
        if !access_is_digest || !refresh_is_digest || !refresh_has_expiry {
            store
                .delete(&ProductOSOIDCTokenStore::relational_delete(
                    Expression::EqualTo("access".to_string(), row.access),
                    None,
                ))
                .await?;
        }
    }
    Ok(())
}

pub struct IssuedTokens {
    pub id: Option<String>,
    pub issued: IssuedToken,
}

pub struct RefreshedTokens {
    pub refreshed: RefreshedToken,
}

pub struct Token {
    access: String,
    refresh: Option<String>,
    refresh_until: Option<DateTime<Utc>>,
    refresh_family_id: Option<String>,
    grant: ApprovedGrant,
}

impl Token {
    /*
    pub fn get_grant(&self) -> &ApprovedGrant {
        &self.grant
    }
    */

    fn from_access(access: Arc<str>, approved_grant: ApprovedGrant) -> Self {
        Token {
            access: access.to_string(),
            refresh: None,
            refresh_until: None,
            refresh_family_id: None,
            grant: approved_grant,
        }
    }

    fn from_refresh(
        access: Arc<str>,
        refresh: Arc<str>,
        refresh_until: DateTime<Utc>,
        refresh_family_id: String,
        approved_grant: ApprovedGrant,
    ) -> Self {
        Token {
            access: access.to_string(),
            refresh: Some(refresh.to_string()),
            refresh_until: Some(refresh_until),
            refresh_family_id: Some(refresh_family_id),
            grant: approved_grant,
        }
    }
}

#[derive(ProductOSRelational)]
#[do_not_pluralize]
pub struct ProductOSOIDCTokenStore {
    /// SHA-256 digest of the opaque bearer token. Raw access and refresh
    /// credentials are returned only once and never persisted.
    access: String,
    refresh: Option<String>,
    /// The refresh-token expiry is deliberately separate from the access grant expiry.
    /// A missing value represents a legacy record and is never refreshable.
    refresh_until: Option<DateTime<Utc>>,
    /// Unique identifier for one refresh-token family. Older deployments have no family
    /// identifier and their refresh tokens are rejected after the rotation migration.
    refresh_family_id: Option<String>,
    subject: Option<Uuid>,
    audience: String,
    grant_until: DateTime<Utc>,
    grant_redirect_uri: String,
    grant_scope: String,
    grant_client_id: String,
    grant_owner_id: String,
    nonce: Option<String>,
}

impl Default for ProductOSOIDCTokenStore {
    fn default() -> Self {
        Self {
            access: "".to_string(),
            refresh: None,
            refresh_until: None,
            refresh_family_id: None,
            subject: Default::default(),
            audience: "".to_string(),
            grant_until: DateTime::from(chrono::Utc::now()),
            grant_redirect_uri: "".to_string(),
            grant_scope: "".to_string(),
            grant_client_id: "".to_string(),
            grant_owner_id: "".to_string(),
            nonce: None,
        }
    }
}

impl ProductOSOIDCTokenStore {
    pub(crate) fn access_context(&self) -> (String, Option<Uuid>, String, String, DateTime<Utc>) {
        (
            self.grant_client_id.clone(),
            self.subject,
            self.audience.clone(),
            self.grant_scope.clone(),
            self.grant_until,
        )
    }

    fn from(token: Token) -> Self {
        Self {
            access: token_digest(&token.access),
            refresh: token.refresh.as_deref().map(token_digest),
            refresh_until: token.refresh_until,
            refresh_family_id: token.refresh_family_id,
            subject: token.grant.subject,
            audience: token.grant.audience,
            grant_until: token.grant.grant.until,
            grant_redirect_uri: token.grant.grant.redirect_uri.to_string(),
            grant_scope: token.grant.grant.scope.to_string(),
            grant_client_id: token.grant.grant.client_id,
            grant_owner_id: token.grant.grant.owner_id,
            nonce: token.grant.nonce,
        }
    }
}

/// A consumed refresh-token digest retained until its family expires. Raw bearer
/// credentials are never persisted, and family lookup lets replay revoke only
/// the affected device session.
#[derive(ProductOSRelational)]
#[do_not_pluralize]
pub(crate) struct ProductOSOIDCRefreshHistoryStore {
    refresh_hash: String,
    family_id: String,
    grant_client_id: String,
    refresh_until: String,
}

impl Default for ProductOSOIDCRefreshHistoryStore {
    fn default() -> Self {
        Self {
            refresh_hash: String::new(),
            family_id: String::new(),
            grant_client_id: String::new(),
            refresh_until: String::new(),
        }
    }
}

#[derive(Clone)]
pub struct ProductOSOIDC2Issuer {
    store: Arc<ProductOSRelationalStore>,
    issuer: String,
    key_id: String,
    signing_key_pkcs8: Option<Arc<Vec<u8>>>,
    log_trace: product_os_log_trace::LogTrace,
}

impl ProductOSOIDC2Issuer {
    pub fn new(identifier: String, relational_store: Arc<ProductOSRelationalStore>) -> Self {
        Self {
            store: relational_store,
            issuer: identifier.clone(),
            key_id: identifier,
            // Signing keys must be configured and persisted by the operator.
            // A process-local key would invalidate all tokens at restart.
            signing_key_pkcs8: None,
            log_trace: product_os_log_trace::LogTrace::noop(),
        }
    }

    pub(crate) fn with_log_trace(mut self, log_trace: product_os_log_trace::LogTrace) -> Self {
        self.log_trace = log_trace;
        self
    }

    async fn observe_delete(
        &self,
        operation: &'static str,
        delete: impl std::future::Future<
            Output = Result<product_os_store::ExecuteResult, product_os_store::ProductOSStoreError>,
        >,
    ) -> Result<(), ()> {
        let mut observation = crate::token_lifecycle::Observation::new(&self.log_trace, operation);
        observation.failure("delete", "operation_failed");
        match delete.await {
            Ok(result) => {
                observation.rows_affected(result.rows_affected);
                observation.finish(Some(("delete", "delete_returned")));
                Ok(())
            }
            Err(error) => {
                observation.storage_error("delete", &error);
                observation.finish(None);
                Err(())
            }
        }
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    pub fn has_signing_key(&self) -> bool {
        self.signing_key_pkcs8.is_some()
    }

    pub fn with_signing_key(
        mut self,
        key_id: String,
        private_key_pkcs8: Vec<u8>,
    ) -> Result<Self, ()> {
        product_os_security::keys::get_public_key(&private_key_pkcs8).map_err(|_| ())?;
        if key_id.is_empty()
            || key_id.len() > 128
            || !key_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._:-".contains(&byte))
        {
            return Err(());
        }
        self.key_id = key_id;
        self.signing_key_pkcs8 = Some(Arc::new(private_key_pkcs8));
        Ok(self)
    }

    pub fn public_signing_key(&self) -> Result<Vec<u8>, ()> {
        let private_key = self.signing_key_pkcs8.as_deref().ok_or(())?;
        product_os_security::keys::get_public_key(private_key).map_err(|_| ())
    }

    fn sign_claims(&self, claims: &Value) -> Result<String, ()> {
        let private_key = self.signing_key_pkcs8.as_deref().ok_or(())?;
        product_os_security::quantum_jwt::sign(claims, Some(&self.key_id), private_key)
            .map_err(|_| ())
    }

    pub async fn revoke_by_token_for_client(&self, token: &str, client_id: &str) -> Result<(), ()> {
        self.observe_delete(
            "revoke_token",
            self.store
                .delete(&ProductOSOIDCTokenStore::relational_delete(
                    Expression::And(
                        Box::new(Expression::Or(
                            Box::new(Expression::EqualTo(
                                "access".to_string(),
                                token_digest(token),
                            )),
                            Box::new(Expression::EqualTo(
                                "refresh".to_string(),
                                token_digest(token),
                            )),
                        )),
                        Box::new(Expression::EqualTo(
                            "grant_client_id".to_string(),
                            client_id.to_owned(),
                        )),
                    ),
                    None,
                )),
        )
        .await
    }

    /// Revoke every access and refresh token issued to one client for one
    /// subject, leaving other client grants for that subject intact.
    pub async fn revoke_by_subject_and_client(
        &self,
        subject: uuid::Uuid,
        client_id: &str,
    ) -> Result<(), ()> {
        self.observe_delete(
            "revoke_subject_client",
            self.store
                .delete(&ProductOSOIDCTokenStore::relational_delete(
                    Expression::And(
                        Box::new(Expression::EqualTo(
                            "subject".to_string(),
                            subject.to_string(),
                        )),
                        Box::new(Expression::EqualTo(
                            "grant_client_id".to_string(),
                            client_id.to_owned(),
                        )),
                    ),
                    None,
                )),
        )
        .await
    }

    /// Revoke every token issued to a client across all account subjects.
    pub async fn revoke_by_client_id(&self, client_id: &str) -> Result<(), ()> {
        self.observe_delete(
            "revoke_client",
            self.store
                .delete(&ProductOSOIDCTokenStore::relational_delete(
                    Expression::EqualTo("grant_client_id".to_string(), client_id.to_owned()),
                    None,
                )),
        )
        .await
    }

    /*
    pub async fn import_grant(&self, token: String, approved_grant: ApprovedGrant) -> Result<(), ()> {
        let key: Arc<str> = Arc::from(token);
        let token = Token::from_access(key.clone(), approved_grant);

        match self.store.insert(&ProductOSOIDCTokenStore::from(token).relational_insert()).await {
            Ok(_) => Ok(()),
            Err(_) => Err(())
        }
    }
    */

    pub async fn issue(
        &self,
        approved_grant: ApprovedGrant,
        client: ProductOSOIDC2Client,
        user: Option<HashMap<String, Value>>,
    ) -> Result<IssuedTokens, ()> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.oauth_oidc.issue",
                    product_os_log_trace::spans::SpanKind::Internal,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut observation =
                crate::token_lifecycle::Observation::new(&self.log_trace, "issue");
            let result = self
                .issue_inner(approved_grant, client, user, &mut observation)
                .await;
            observation.finish(
                result
                    .as_ref()
                    .ok()
                    .map(|_| ("insert", "issuance_returned")),
            );
            result
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    async fn issue_inner(
        &self,
        approved_grant: ApprovedGrant,
        client: ProductOSOIDC2Client,
        user: Option<HashMap<String, Value>>,
        observation: &mut crate::token_lifecycle::Observation<'_>,
    ) -> Result<IssuedTokens, ()> {
        let now = Utc::now();
        let grant_until = approved_grant.grant.until;
        if grant_until <= now {
            observation.rejected("expiry_validation", "grant_expired");
            return Err(());
        }
        if client.get_client_id() != approved_grant.grant.client_id {
            observation.rejected("client_validation", "client_mismatch");
            return Err(());
        }
        let grant_scope = approved_grant.grant.scope.to_string();
        let grant_client_id = approved_grant.grant.client_id.clone();
        let audience = approved_grant.audience.clone();
        let subject = approved_grant
            .subject
            .map(|subject| subject.to_string())
            .unwrap_or_else(|| grant_client_id.clone());
        let mut access_claims = serde_json::Map::new();
        access_claims.insert("iss".into(), Value::String(self.issuer.clone()));
        access_claims.insert("sub".into(), Value::String(subject.clone()));
        access_claims.insert("aud".into(), Value::String(audience.clone()));
        access_claims.insert("iat".into(), Value::from(now.timestamp()));
        access_claims.insert("exp".into(), Value::from(grant_until.timestamp()));
        access_claims.insert("scope".into(), Value::String(grant_scope.clone()));
        observation.failure("access_signing", "signing_failed");
        let access_source = self.sign_claims(&Value::Object(access_claims))?;

        let id_source = if let Some(subject_id) = approved_grant.subject.filter(|_| {
            grant_scope
                .split_ascii_whitespace()
                .any(|scope| scope == "openid")
        }) {
            let mut id_claims = serde_json::Map::new();
            id_claims.insert("iss".into(), Value::String(self.issuer.clone()));
            id_claims.insert("sub".into(), Value::String(subject_id.to_string()));
            id_claims.insert("aud".into(), Value::String(grant_client_id.clone()));
            id_claims.insert("iat".into(), Value::from(now.timestamp()));
            id_claims.insert("exp".into(), Value::from(grant_until.timestamp()));
            id_claims.insert("auth_time".into(), Value::from(now.timestamp()));
            if let Some(nonce) = approved_grant.nonce.as_ref() {
                id_claims.insert("nonce".into(), Value::String(nonce.clone()));
            }
            if let Some(user_claims) = user {
                for (name, value) in user_claims {
                    if matches!(
                        name.as_str(),
                        "iss"
                            | "sub"
                            | "aud"
                            | "iat"
                            | "exp"
                            | "nonce"
                            | "auth_time"
                            | "azp"
                            | "at_hash"
                            | "c_hash"
                            | "jti"
                            | "sid"
                    ) {
                        observation.rejected("identity_claim_validation", "reserved_claim");
                        return Err(());
                    }
                    id_claims.insert(name, value);
                }
            }
            observation.failure("identity_signing", "signing_failed");
            Some(self.sign_claims(&Value::Object(id_claims))?)
        } else {
            None
        };

        let refresh_grant_until = now + client.get_refresh_lifetime();
        let refresh_source = if refresh_grant_until > now {
            Some(product_os_security::RandomGenerator::new(None).get_random_string(64))
        } else {
            None
        };

        let access: Arc<str> = Arc::from(access_source.as_str());
        let token = match refresh_source.as_deref() {
            Some(refresh) => Token::from_refresh(
                access,
                Arc::from(refresh),
                refresh_grant_until,
                Uuid::new_v4().to_string(),
                approved_grant,
            ),
            None => Token::from_access(access, approved_grant),
        };

        observation.failure("insert", "operation_failed");
        match self
            .store
            .insert(&ProductOSOIDCTokenStore::from(token).relational_insert())
            .await
        {
            Ok(result) => {
                observation.rows_affected(result.rows_affected);
                Ok(IssuedTokens {
                    id: id_source,
                    issued: IssuedToken {
                        token: access_source,
                        refresh: refresh_source,
                        until: grant_until,
                        token_type: TokenType::Bearer,
                    },
                })
            }
            Err(error) => {
                observation.storage_error("insert", &error);
                Err(())
            }
        }
    }

    /// Rotate one refresh-token family in a transaction. The presented opaque
    /// token is one-use; a replay revokes only the family tied to that token.
    pub async fn rotate_refresh(
        &self,
        refresh: &str,
        approved_grant: ApprovedGrant,
        client: ProductOSOIDC2Client,
    ) -> Result<RefreshedTokens, ()> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.oauth_oidc.rotate_refresh",
                    product_os_log_trace::spans::SpanKind::Internal,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut observation =
                crate::token_lifecycle::Observation::new(&self.log_trace, "rotate_refresh");
            let result = self
                .rotate_refresh_inner(refresh, approved_grant, client, &mut observation)
                .await;
            observation.finish(
                result
                    .as_ref()
                    .ok()
                    .map(|_| ("transaction", "rotation_committed")),
            );
            result
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    async fn rotate_refresh_inner(
        &self,
        refresh: &str,
        mut approved_grant: ApprovedGrant,
        client: ProductOSOIDC2Client,
        observation: &mut crate::token_lifecycle::Observation<'_>,
    ) -> Result<RefreshedTokens, ()> {
        if client.get_client_id() != approved_grant.grant.client_id {
            observation.rejected("client_validation", "client_mismatch");
            return Err(());
        }
        let refresh_hash = token_digest(refresh);
        observation.failure("refresh_lookup", "operation_failed");
        let original = self
            .store
            .get_one::<ProductOSOIDCTokenStore>(&ProductOSOIDCTokenStore::relational_query_basic(
                product_os_store::Fields::All,
                Some(Expression::And(
                    Box::new(Expression::EqualTo("refresh".into(), refresh_hash.clone())),
                    Box::new(Expression::EqualTo(
                        "grant_client_id".into(),
                        client.get_client_id().to_owned(),
                    )),
                )),
            ))
            .await
            .map_err(|error| observation.storage_error("refresh_lookup", &error))?
            .ok_or_else(|| observation.rejected("refresh_lookup", "refresh_missing"))?;
        let refresh_until = original
            .refresh_until
            .filter(|until| *until > Utc::now())
            .ok_or_else(|| observation.rejected("expiry_validation", "refresh_expired"))?;
        let family_id = original
            .refresh_family_id
            .clone()
            .filter(|id| !id.is_empty())
            .ok_or_else(|| observation.rejected("family_validation", "family_missing"))?;

        let now = Utc::now();
        let grant_until = now + client.get_grant_lifetime();
        if grant_until <= now
            || !scope_matches(&original.grant_scope, &approved_grant.grant.scope)
            || approved_grant.audience != original.audience
            || approved_grant.subject != original.subject
        {
            observation.rejected("grant_validation", "grant_mismatch");
            return Err(());
        }
        let subject = approved_grant
            .subject
            .map(|subject| subject.to_string())
            .unwrap_or_else(|| original.grant_client_id.clone());
        let mut claims = serde_json::Map::new();
        claims.insert("iss".into(), Value::String(self.issuer.clone()));
        claims.insert("sub".into(), Value::String(subject));
        claims.insert("aud".into(), Value::String(original.audience.clone()));
        claims.insert("iat".into(), Value::from(now.timestamp()));
        claims.insert("exp".into(), Value::from(grant_until.timestamp()));
        claims.insert("scope".into(), Value::String(original.grant_scope.clone()));
        observation.failure("signing", "signing_failed");
        let access_source = self.sign_claims(&Value::Object(claims))?;
        let refresh_source = product_os_security::RandomGenerator::new(None).get_random_string(64);

        approved_grant.grant.until = grant_until;
        let access: Arc<str> = Arc::from(access_source.as_str());
        let new_refresh: Arc<str> = Arc::from(refresh_source.as_str());
        let token = Token::from_refresh(
            access,
            new_refresh,
            refresh_until,
            family_id.clone(),
            approved_grant,
        );
        let updated = ProductOSOIDCTokenStore::from(token);
        let backend = match self.store.kind() {
            "postgres" => ProductOSRelationalStorageType::Postgres,
            "sqlite" => ProductOSRelationalStorageType::Sqlite,
            _ => ProductOSRelationalStorageType::Sink,
        };
        observation.failure("statement_preparation", "statement_failed");
        let update_sql = ProductOSRelationalStore::get_instruction(
            &updated.relational_update(
                Expression::And(
                    Box::new(Expression::EqualTo("refresh".into(), refresh_hash.clone())),
                    Box::new(Expression::EqualTo(
                        "grant_client_id".into(),
                        client.get_client_id().to_owned(),
                    )),
                ),
                None,
            ),
            backend,
        )
        .map_err(|_| ())?;
        let new_refresh_hash = token_digest(&refresh_source);
        let history_sql = format!(
            "INSERT INTO ProductOSOIDCRefreshHistoryStore (refresh_hash, family_id, grant_client_id, refresh_until) SELECT {}, {}, {}, {} WHERE EXISTS (SELECT 1 FROM ProductOSOIDCTokenStore WHERE refresh = {} AND refresh_family_id = {} AND grant_client_id = {})",
            sql_literal(&refresh_hash),
            sql_literal(&family_id),
            sql_literal(client.get_client_id()),
            sql_literal(&refresh_until.to_rfc3339()),
            sql_literal(&new_refresh_hash),
            sql_literal(&family_id),
            sql_literal(client.get_client_id()),
        );
        observation.failure("transaction", "operation_failed");
        let results = self
            .store
            .transaction_raw(&[update_sql, history_sql])
            .await
            .map_err(|error| observation.storage_error("transaction", &error))?;
        if let Some(update) = results.first() {
            observation.rows_affected(update.rows_affected);
        }
        if results
            .first()
            .is_none_or(|result| result.rows_affected != 1)
        {
            observation.failure("conditional_update", "rotation_conflict");
            let _ = self
                .revoke_replayed_refresh(refresh, client.get_client_id())
                .await;
            return Err(());
        }
        if results
            .get(1)
            .is_none_or(|result| result.rows_affected != 1)
        {
            observation.failure("history_insert", "history_missing");
            self.revoke_refresh_family(&family_id, client.get_client_id())
                .await?;
            return Err(());
        }
        Ok(RefreshedTokens {
            refreshed: RefreshedToken {
                token: access_source,
                refresh: Some(refresh_source),
                until: grant_until,
                token_type: TokenType::Bearer,
            },
        })
    }

    /// If a refresh credential has already been consumed, revoke its active
    /// family and return true. Call only after the client has authenticated.
    pub async fn revoke_replayed_refresh(
        &self,
        refresh: &str,
        client_id: &str,
    ) -> Result<bool, ()> {
        let mut observation =
            crate::token_lifecycle::Observation::new(&self.log_trace, "revoke_replayed_refresh");
        let result = self
            .revoke_replayed_refresh_inner(refresh, client_id, &mut observation)
            .await;
        observation.finish(match &result {
            Ok(true) => Some(("family_delete", "replay_revoked")),
            Ok(false) => Some(("history_lookup", "history_not_found")),
            Err(()) => None,
        });
        result
    }

    async fn revoke_replayed_refresh_inner(
        &self,
        refresh: &str,
        client_id: &str,
        observation: &mut crate::token_lifecycle::Observation<'_>,
    ) -> Result<bool, ()> {
        observation.failure("history_lookup", "operation_failed");
        let history = self
            .store
            .get_one::<ProductOSOIDCRefreshHistoryStore>(
                &ProductOSOIDCRefreshHistoryStore::relational_query_basic(
                    product_os_store::Fields::All,
                    Some(Expression::And(
                        Box::new(Expression::EqualTo(
                            "refresh_hash".to_string(),
                            token_digest(refresh),
                        )),
                        Box::new(Expression::EqualTo(
                            "grant_client_id".to_string(),
                            client_id.to_owned(),
                        )),
                    )),
                ),
            )
            .await
            .map_err(|error| observation.storage_error("history_lookup", &error))?;
        let Some(history) = history else {
            return Ok(false);
        };
        observation.failure("family_delete", "family_delete_failed");
        self.revoke_refresh_family(&history.family_id, client_id)
            .await?;
        Ok(true)
    }

    async fn revoke_refresh_family(&self, family_id: &str, client_id: &str) -> Result<(), ()> {
        self.observe_delete(
            "revoke_refresh_family",
            self.store
                .delete(&ProductOSOIDCTokenStore::relational_delete(
                    Expression::And(
                        Box::new(Expression::EqualTo(
                            "refresh_family_id".to_string(),
                            family_id.to_owned(),
                        )),
                        Box::new(Expression::EqualTo(
                            "grant_client_id".to_string(),
                            client_id.to_owned(),
                        )),
                    ),
                    None,
                )),
        )
        .await
    }

    pub async fn recover_refresh<'a>(
        &'a self,
        token: &'a str,
    ) -> Result<Option<ApprovedGrant>, ()> {
        #[cfg(feature = "distributed-tracing")]
        let span = {
            static DESCRIPTOR: product_os_log_trace::spans::SpanDescriptor =
                product_os_log_trace::spans::SpanDescriptor::new(
                    "product_os.oauth_oidc.recover_refresh",
                    product_os_log_trace::spans::SpanKind::Internal,
                    &[],
                );
            product_os_log_trace::opentelemetry::start_span(&DESCRIPTOR)
        };
        let operation = async {
            let mut observation =
                crate::token_lifecycle::Observation::new(&self.log_trace, "recover_refresh");
            let result = self.recover_refresh_inner(token, &mut observation).await;
            observation.finish(if matches!(&result, Ok(Some(_))) {
                Some(("grant_recovery", "refresh_found"))
            } else {
                None
            });
            result
        };
        #[cfg(feature = "distributed-tracing")]
        let operation = span.instrument_result(operation);
        operation.await
    }

    async fn recover_refresh_inner(
        &self,
        token: &str,
        observation: &mut crate::token_lifecycle::Observation<'_>,
    ) -> Result<Option<ApprovedGrant>, ()> {
        observation.failure("refresh_lookup", "operation_failed");
        // Check if the token actually exists
        match self
            .store
            .get_one::<ProductOSOIDCTokenStore>(&ProductOSOIDCTokenStore::relational_query_basic(
                product_os_store::Fields::All,
                Some(product_os_store::Expression::EqualTo(
                    "refresh".to_string(),
                    token_digest(token),
                )),
            ))
            .await
        {
            Ok(res) => match res {
                None => {
                    observation.rejected("refresh_lookup", "refresh_missing");
                    Err(())
                }
                Some(c) if c.refresh_until.is_some_and(|until| until > Utc::now()) => {
                    observation.failure("grant_decode", "grant_decode_failed");
                    let scope = Scope::from_str(c.grant_scope.as_str()).map_err(|_| ())?;
                    let redirect_uri =
                        url::Url::from_str(c.grant_redirect_uri.as_str()).map_err(|_| ())?;
                    Ok(Some(ApprovedGrant::new(
                        Grant {
                            owner_id: c.grant_owner_id.to_string(),
                            client_id: c.grant_client_id.to_string(),
                            scope,
                            redirect_uri,
                            until: c.grant_until,
                            extensions: Default::default(),
                        },
                        c.subject,
                        c.audience,
                        None,
                        c.nonce,
                        None,
                    )))
                }
                Some(_) => {
                    observation.rejected("expiry_validation", "refresh_expired");
                    Ok(None)
                }
            },
            Err(error) => {
                observation.storage_error("refresh_lookup", &error);
                Err(())
            }
        }
    }
}

#[cfg(test)]
mod token_diagnostic_tests {
    use super::*;
    use crate::{AccessTokenAuthenticationError, ProductOSOIDCServer};
    use product_os_log_trace::tracing::{
        product_os_server_default_policy, validate_policy_coverage, EventLevel,
    };
    use product_os_log_trace::{
        EmitError, Event, EventContext, EventHook, FieldValue, Identifier, LogTrace,
    };
    use std::sync::Mutex;

    #[test]
    fn scope_comparison_ignores_order_and_rejects_changes() {
        let expected = Scope::from_str("openid profile").unwrap();
        assert!(scope_matches("profile openid", &expected));
        assert!(!scope_matches("openid", &expected));
        assert!(!scope_matches("openid profile extra", &expected));
        assert!(!scope_matches("openid\tprofile", &expected));
    }

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, EventLevel, Vec<(String, String)>)>>);
    fn context() -> EventContext {
        EventContext {
            request_id: Some(Identifier([7; 16])),
            trace_id: Some(Identifier([9; 16])),
            span_id: None,
            operation_id: None,
        }
    }
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            assert_eq!(event.context, context());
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
                                FieldValue::Explanation(v) => v.as_str().into(),
                                FieldValue::DurationMs(v) => v.to_string(),
                                FieldValue::Count(v) => v.to_string(),
                                _ => panic!("unexpected token field"),
                            },
                        )
                    })
                    .collect(),
            ));
            Ok(())
        }
    }
    fn server(
        store: Arc<ProductOSRelationalStore>,
        capture: &'static Capture,
    ) -> ProductOSOIDCServer {
        ProductOSOIDCServer::new(
            "PRIVATE_AUTHORITY".into(),
            serde_json::json!({"issuer": "PRIVATE_ISSUER"}),
            store,
        )
        .with_log_trace(LogTrace::from_static(capture))
    }

    #[tokio::test]
    async fn diagnostic_issuance_reports_validation_signing_and_insert() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture).with_context(context());
        let config = product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sqlite,
            db_name: ":memory:".into(),
            ..Default::default()
        };
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        store.connect().await.unwrap();
        let store = Arc::new(store);
        crate::setup_oidc_store(store.clone()).await.unwrap();
        let issuer =
            ProductOSOIDC2Issuer::new("PRIVATE_ISSUER".into(), store.clone()).with_log_trace(trace);
        let client = || {
            ProductOSOIDC2Client::new_public(
                "PRIVATE_CLIENT".into(),
                "PRIVATE_APP".into(),
                url::Url::parse("https://private.example/callback").unwrap(),
                Scope::from_str("openid read").unwrap(),
                chrono::Duration::minutes(5),
                chrono::Duration::minutes(10),
                chrono::Duration::minutes(20),
            )
        };
        let grant = |client_id: &str, expired: bool| {
            ApprovedGrant::new(
                Grant {
                    owner_id: "PRIVATE_OWNER".into(),
                    client_id: client_id.into(),
                    scope: Scope::from_str("openid read").unwrap(),
                    redirect_uri: url::Url::parse("https://private.example/callback").unwrap(),
                    until: Utc::now() + chrono::Duration::minutes(if expired { -1 } else { 10 }),
                    extensions: Default::default(),
                },
                Some(Uuid::from_u128(123)),
                "PRIVATE_AUDIENCE".into(),
                None,
                Some("PRIVATE_NONCE".into()),
                None,
            )
        };
        assert!(issuer
            .issue(grant("PRIVATE_CLIENT", true), client(), None)
            .await
            .is_err());
        assert!(issuer
            .issue(grant("PRIVATE_OTHER", false), client(), None)
            .await
            .is_err());
        assert!(issuer
            .issue(grant("PRIVATE_CLIENT", false), client(), None)
            .await
            .is_err());
        let issuer = issuer
            .with_signing_key(
                "test-key".into(),
                product_os_security::keys::generate_public_private_keys().unwrap(),
            )
            .unwrap();
        let claims = HashMap::from([("iss".into(), Value::String("PRIVATE_CLAIM".into()))]);
        assert!(issuer
            .issue(grant("PRIVATE_CLIENT", false), client(), Some(claims))
            .await
            .is_err());
        assert!(issuer
            .issue(grant("PRIVATE_CLIENT", false), client(), None)
            .await
            .is_ok());
        store
            .execute_raw("DROP TABLE ProductOSOIDCTokenStore")
            .await
            .unwrap();
        assert!(issuer
            .issue(grant("PRIVATE_CLIENT", false), client(), None)
            .await
            .is_err());
        let records = capture.0.lock().unwrap();
        for (reason, level) in [
            ("grant_expired", EventLevel::Warn),
            ("client_mismatch", EventLevel::Warn),
            ("signing_failed", EventLevel::Error),
            ("reserved_claim", EventLevel::Warn),
            ("issuance_returned", EventLevel::Debug),
            ("storage_failed", EventLevel::Error),
        ] {
            assert!(
                records.iter().any(|(_, actual_level, fields)| {
                    *actual_level == level
                        && fields.contains(&("operation".into(), "issue".into()))
                        && fields.contains(&("reason".into(), reason.into()))
                }),
                "missing {reason}"
            );
        }
        assert!(!format!("{records:?}").contains("PRIVATE_"));
        assert!(!format!("{records:?}").contains("private.example"));
    }

    #[tokio::test]
    async fn diagnostic_refresh_and_revocation_report_observed_stages_without_credentials() {
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture).with_context(context());
        let config = product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sqlite,
            db_name: ":memory:".into(),
            ..Default::default()
        };
        let disconnected = ProductOSOIDC2Issuer::new(
            "PRIVATE_ISSUER".into(),
            Arc::new(ProductOSRelationalStore::try_new(&config).unwrap()),
        )
        .with_log_trace(trace.clone());
        assert!(disconnected
            .recover_refresh("PRIVATE_REFRESH")
            .await
            .is_err());
        assert!(disconnected
            .revoke_by_token_for_client("PRIVATE_TOKEN", "PRIVATE_CLIENT")
            .await
            .is_err());

        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        store.connect().await.unwrap();
        let store = Arc::new(store);
        crate::setup_oidc_store(store.clone()).await.unwrap();
        let issuer = ProductOSOIDC2Issuer::new("PRIVATE_ISSUER".into(), store.clone())
            .with_log_trace(trace.clone());
        let record = ProductOSOIDCTokenStore {
            access: token_digest("PRIVATE_ACCESS"),
            refresh: Some(token_digest("PRIVATE_REFRESH")),
            refresh_until: Some(Utc::now() + chrono::Duration::minutes(20)),
            refresh_family_id: Some("PRIVATE_FAMILY".into()),
            audience: "PRIVATE_AUDIENCE".into(),
            grant_until: Utc::now() + chrono::Duration::minutes(10),
            grant_redirect_uri: "https://private.example/callback".into(),
            grant_scope: "read".into(),
            grant_client_id: "PRIVATE_CLIENT".into(),
            grant_owner_id: "PRIVATE_OWNER".into(),
            ..Default::default()
        };
        store.insert(&record.relational_insert()).await.unwrap();
        for (name, until, redirect) in [
            (
                "PRIVATE_EXPIRED",
                Utc::now() - chrono::Duration::minutes(1),
                "https://private.example/callback",
            ),
            (
                "PRIVATE_CORRUPT",
                Utc::now() + chrono::Duration::minutes(20),
                "invalid redirect",
            ),
        ] {
            let record = ProductOSOIDCTokenStore {
                access: token_digest(&format!("access-{name}")),
                refresh: Some(token_digest(name)),
                refresh_until: Some(until),
                grant_redirect_uri: redirect.into(),
                grant_scope: "read".into(),
                ..Default::default()
            };
            store.insert(&record.relational_insert()).await.unwrap();
        }
        assert!(issuer.recover_refresh("PRIVATE_UNKNOWN").await.is_err());
        assert!(matches!(
            issuer.recover_refresh("PRIVATE_EXPIRED").await,
            Ok(None)
        ));
        assert!(issuer.recover_refresh("PRIVATE_CORRUPT").await.is_err());
        let grant = issuer
            .recover_refresh("PRIVATE_REFRESH")
            .await
            .unwrap()
            .unwrap();
        let client = || {
            ProductOSOIDC2Client::new_public(
                "PRIVATE_CLIENT".into(),
                "PRIVATE_APP".into(),
                url::Url::parse("https://private.example/callback").unwrap(),
                Scope::from_str("read").unwrap(),
                chrono::Duration::minutes(5),
                chrono::Duration::minutes(10),
                chrono::Duration::minutes(20),
            )
        };
        assert!(issuer
            .rotate_refresh("PRIVATE_REFRESH", grant, client())
            .await
            .is_err());
        let issuer = issuer
            .with_signing_key(
                "test-key".into(),
                product_os_security::keys::generate_public_private_keys().unwrap(),
            )
            .unwrap();
        let grant = issuer
            .recover_refresh("PRIVATE_REFRESH")
            .await
            .unwrap()
            .unwrap();
        let rotated = issuer
            .rotate_refresh("PRIVATE_REFRESH", grant, client())
            .await
            .unwrap();
        assert!(issuer
            .revoke_replayed_refresh("PRIVATE_REFRESH", "PRIVATE_CLIENT")
            .await
            .unwrap());
        assert!(issuer
            .recover_refresh(rotated.refreshed.refresh.as_deref().unwrap())
            .await
            .is_err());
        assert!(!issuer
            .revoke_replayed_refresh("PRIVATE_UNKNOWN", "PRIVATE_CLIENT")
            .await
            .unwrap());
        // A backend can return success while suppressing the history insert.
        // Preserve the already-confirmed update count on this failure path.
        let suppressed = ProductOSOIDCTokenStore {
            access: token_digest("PRIVATE_ACCESS_IGNORED"),
            refresh: Some(token_digest("PRIVATE_REFRESH_IGNORED")),
            refresh_until: Some(Utc::now() + chrono::Duration::minutes(20)),
            refresh_family_id: Some("PRIVATE_FAMILY_IGNORED".into()),
            audience: "PRIVATE_AUDIENCE".into(),
            grant_until: Utc::now() + chrono::Duration::minutes(10),
            grant_redirect_uri: "https://private.example/callback".into(),
            grant_scope: "read".into(),
            grant_client_id: "PRIVATE_CLIENT".into(),
            grant_owner_id: "PRIVATE_OWNER".into(),
            ..Default::default()
        };
        store.insert(&suppressed.relational_insert()).await.unwrap();
        let grant = issuer
            .recover_refresh("PRIVATE_REFRESH_IGNORED")
            .await
            .unwrap()
            .unwrap();
        store.execute_raw("CREATE TRIGGER suppress_history BEFORE INSERT ON ProductOSOIDCRefreshHistoryStore BEGIN SELECT RAISE(IGNORE); END").await.unwrap();
        assert!(issuer
            .rotate_refresh("PRIVATE_REFRESH_IGNORED", grant, client())
            .await
            .is_err());
        assert!(issuer
            .recover_refresh("PRIVATE_REFRESH_IGNORED")
            .await
            .is_err());

        issuer
            .revoke_by_token_for_client("PRIVATE_UNKNOWN", "PRIVATE_CLIENT")
            .await
            .unwrap();

        let mut interrupted = crate::token_lifecycle::Observation::new(&trace, "rotate_refresh");
        interrupted.failure("transaction", "operation_failed");
        drop(interrupted);
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _observation = crate::token_lifecycle::Observation::new(&trace, "rotate_refresh");
            panic!("PRIVATE_PANIC");
        }));

        let records = capture.0.lock().unwrap();
        let has = |operation: &str, reason: &str, level: EventLevel| {
            records.iter().any(|(_, actual_level, fields)| {
                *actual_level == level
                    && fields.contains(&("operation".into(), operation.into()))
                    && fields.contains(&("reason".into(), reason.into()))
            })
        };
        assert!(has("recover_refresh", "storage_failed", EventLevel::Error));
        assert!(has("revoke_token", "storage_failed", EventLevel::Error));
        assert!(has("recover_refresh", "refresh_missing", EventLevel::Warn));
        assert!(has("recover_refresh", "refresh_expired", EventLevel::Warn));
        assert!(has(
            "recover_refresh",
            "grant_decode_failed",
            EventLevel::Error
        ));
        assert!(has("recover_refresh", "refresh_found", EventLevel::Debug));
        assert!(has("rotate_refresh", "signing_failed", EventLevel::Error));
        assert!(has(
            "rotate_refresh",
            "rotation_committed",
            EventLevel::Debug
        ));
        assert!(has(
            "revoke_replayed_refresh",
            "replay_revoked",
            EventLevel::Debug
        ));
        assert!(has(
            "revoke_replayed_refresh",
            "history_not_found",
            EventLevel::Debug
        ));
        assert!(records.iter().any(|(_, level, fields)| {
            *level == EventLevel::Error
                && fields.contains(&("operation".into(), "rotate_refresh".into()))
                && fields.contains(&("reason".into(), "history_missing".into()))
                && fields.contains(&("rows_affected".into(), "1".into()))
        }));
        assert!(has(
            "revoke_refresh_family",
            "delete_returned",
            EventLevel::Debug
        ));
        assert!(has("revoke_token", "delete_returned", EventLevel::Debug));
        assert!(records.iter().any(|(_, _, fields)| {
            fields.contains(&("operation".into(), "revoke_token".into()))
                && fields.contains(&("rows_affected".into(), "0".into()))
        }));
        assert!(has("rotate_refresh", "future_dropped", EventLevel::Warn));
        assert!(has("rotate_refresh", "panic_unwind", EventLevel::Error));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
        assert!(!format!("{records:?}").contains("private.example"));
    }

    #[tokio::test]
    async fn diagnostic_token_sqlite_branches_keep_public_errors_and_safe_causes() {
        let capture = Box::leak(Box::new(Capture::default()));
        let config = product_os_store::RelationalStore {
            enabled: true,
            kind: product_os_store::RelationalKind::Sqlite,
            db_name: ":memory:".into(),
            ..Default::default()
        };
        let disconnected = server(
            Arc::new(ProductOSRelationalStore::try_new(&config).unwrap()),
            capture,
        );
        assert_eq!(
            disconnected
                .authenticate_access_token_with_context("PRIVATE_TOKEN", context())
                .await
                .unwrap_err(),
            AccessTokenAuthenticationError::StorageUnavailable
        );
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        store.connect().await.unwrap();
        let store = Arc::new(store);
        crate::setup_oidc_store(store.clone()).await.unwrap();
        let server = server(store.clone(), capture);
        assert_eq!(
            server
                .authenticate_access_token_with_context("PRIVATE_UNKNOWN", context())
                .await
                .unwrap_err(),
            AccessTokenAuthenticationError::InvalidOrExpired
        );
        for (token, expires_at) in [
            ("PRIVATE_EXPIRED", Utc::now() - chrono::Duration::minutes(1)),
            ("PRIVATE_ACTIVE", Utc::now() + chrono::Duration::minutes(10)),
        ] {
            let record = ProductOSOIDCTokenStore {
                access: token_digest(token),
                grant_until: expires_at,
                grant_client_id: "PRIVATE_CLIENT".into(),
                grant_scope: "PRIVATE_SCOPE".into(),
                audience: "PRIVATE_AUDIENCE".into(),
                ..Default::default()
            };
            store.insert(&record.relational_insert()).await.unwrap();
        }
        assert_eq!(
            server
                .authenticate_access_token_with_context("PRIVATE_EXPIRED", context())
                .await
                .unwrap_err(),
            AccessTokenAuthenticationError::InvalidOrExpired
        );
        assert_eq!(
            server
                .authenticate_access_token_with_context("PRIVATE_ACTIVE", context())
                .await
                .unwrap_err(),
            AccessTokenAuthenticationError::InvalidOrExpired
        );
        server
            .register_client(ProductOSOIDC2Client::new_public(
                "PRIVATE_CLIENT".into(),
                "PRIVATE_APP".into(),
                url::Url::parse("https://private.example/PRIVATE_CALLBACK").unwrap(),
                Scope::from_str("read").unwrap(),
                chrono::Duration::minutes(5),
                chrono::Duration::minutes(10),
                chrono::Duration::minutes(20),
            ))
            .await
            .unwrap();
        let token = server
            .authenticate_access_token_with_context("PRIVATE_ACTIVE", context())
            .await
            .unwrap();
        assert_eq!(token.issuer.as_deref(), Some("PRIVATE_ISSUER"));
        store
            .execute_raw("DROP TABLE ProductOSOIDCClientStore")
            .await
            .unwrap();
        assert_eq!(
            server
                .authenticate_access_token_with_context("PRIVATE_ACTIVE", context())
                .await
                .unwrap_err(),
            AccessTokenAuthenticationError::StorageUnavailable
        );
        store
            .execute_raw("DROP TABLE ProductOSOIDCTokenStore")
            .await
            .unwrap();
        assert_eq!(
            server
                .authenticate_access_token_with_context("PRIVATE_ACTIVE", context())
                .await
                .unwrap_err(),
            AccessTokenAuthenticationError::StorageUnavailable
        );
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 7, "{rows:?}");
        for ((code, level, fields), (suffix, expected_level, reason, stage)) in rows.iter().zip([
            (
                "failed",
                EventLevel::Error,
                "token_lookup_failed",
                "token_lookup",
            ),
            (
                "rejected",
                EventLevel::Warn,
                "token_missing",
                "token_lookup",
            ),
            (
                "rejected",
                EventLevel::Warn,
                "token_expired",
                "expiry_check",
            ),
            (
                "rejected",
                EventLevel::Warn,
                "client_unregistered",
                "client_lookup",
            ),
            (
                "authenticated",
                EventLevel::Debug,
                "token_active",
                "validated",
            ),
            (
                "failed",
                EventLevel::Error,
                "client_lookup_failed",
                "client_lookup",
            ),
            (
                "failed",
                EventLevel::Error,
                "token_lookup_failed",
                "token_lookup",
            ),
        ]) {
            assert_eq!(code, &format!("product_os.oauth.access_token.{suffix}"));
            assert_eq!(*level, expected_level);
            assert!(fields.contains(&("reason".into(), reason.into())));
            assert!(fields.contains(&("stage".into(), stage.into())));
        }
        for index in [5, 6] {
            assert!(rows[index]
                .2
                .contains(&("cause_reason".into(), "database_failed".into())));
        }
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
        assert!(!format!("{rows:?}").contains(&token_digest("PRIVATE_ACTIVE")));
    }

    #[tokio::test]
    async fn diagnostic_token_guard_drop_unwind_and_manifest_preserve_context() {
        use std::{
            future::Future,
            task::{Context, Waker},
        };
        let capture = Box::leak(Box::new(Capture::default()));
        let trace = LogTrace::from_static(capture);
        for stage in ["token_lookup", "client_lookup"] {
            let future = async {
                let mut observation = crate::token_diagnostics::Observation::new(&trace, context());
                observation.detail.stage = stage;
                std::future::pending::<()>().await;
                drop(observation);
            };
            let mut future = Box::pin(future);
            assert!(future
                .as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending());
            drop(future);
        }
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _observation = crate::token_diagnostics::Observation::new(&trace, context());
            panic!("PRIVATE_TOKEN_PANIC");
        }))
        .is_err());
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), 3);
        assert!(rows[..2]
            .iter()
            .all(|(code, level, fields)| code.ends_with("interrupted")
                && *level == EventLevel::Info
                && fields.contains(&("reason".into(), "future_dropped".into()))));
        assert!(rows[2].0.ends_with("panicked"));
        assert_eq!(rows[2].1, EventLevel::Error);
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
        for descriptor in crate::events::ALL
            .iter()
            .filter(|d| d.code.as_str().contains(".access_token."))
        {
            validate_policy_coverage(
                descriptor,
                product_os_server_default_policy(descriptor.code.as_str()),
                &[],
            )
            .unwrap();
        }
    }
}
