use chrono::{DateTime, Utc};
use oxide_auth::endpoint::Scope;
use parking_lot::Mutex;
use product_os_security::RandomGeneratorTemplate;
use std::str::FromStr;
use std::sync::Arc;
use uuid::Uuid;

use oxide_auth::code_grant::extensions::Pkce;
use oxide_auth::primitives::grant::Grant;
use oxide_auth::primitives::grant::{Extensions, Value};

use product_os_store::{Expression, ProductOSRelationalObject, ProductOSRelationalStore};
use product_os_store_macros::{do_not_pluralize, ProductOSRelational};

pub struct ApprovedGrant {
    pub grant: Grant,
    pub subject: Option<Uuid>,
    pub audience: String,
    pub challenge_method: Option<Value>,
    pub nonce: Option<String>,
    pub code: String,
}

impl ApprovedGrant {
    pub fn new(
        grant: Grant,
        subject: Option<Uuid>,
        audience: String,
        challenge_method: Option<Value>,
        nonce: Option<String>,
        code: Option<String>,
    ) -> Self {
        Self {
            grant,
            subject,
            audience,
            challenge_method,
            nonce,
            code: match code {
                None => "".to_string(),
                Some(c) => c,
            },
        }
    }

    pub fn get_challenge_method_value(challenge_method: String) -> Option<Value> {
        Some(Value::Public(Some(challenge_method)))
    }
}

#[derive(Debug, ProductOSRelational)]
#[do_not_pluralize]
pub struct ProductOSOIDCGrantStore {
    pub code: String,
    pub owner_id: String,
    pub subject: Option<Uuid>,
    pub client_id: String,
    pub audience: String,
    pub scope: String,
    pub redirect_uri: String,
    pub until: DateTime<Utc>,
    pub nonce: Option<String>,
    /// SQLite persists booleans as integer values and the relational decoder
    /// reads those values as `i64`, so keep this flag in its native storage form.
    pub pkce_extension: i64,
    pub pkce_challenge: String,
    pub pkce_challenge_method: String,
}

impl Default for ProductOSOIDCGrantStore {
    fn default() -> Self {
        Self {
            code: "".to_string(),
            owner_id: "".to_string(),
            subject: None,
            client_id: "".to_string(),
            audience: "".to_string(),
            scope: "".to_string(),
            redirect_uri: "".to_string(),
            until: chrono::Utc::now(),
            nonce: None,
            pkce_extension: 0,
            pkce_challenge: "".to_string(),
            pkce_challenge_method: "".to_string(),
        }
    }
}

impl ProductOSOIDCGrantStore {
    pub fn from(approved_grant: ApprovedGrant) -> Self {
        let pkce = Pkce::required();
        let mut pkce_extension = approved_grant.grant.extensions.clone().remove(&pkce);
        let (pkce_challenge, pkce_challenge_method) = if let Some(ref mut p) = pkce_extension {
            let challenge = p.private_value().unwrap().unwrap().to_owned();
            let method = approved_grant
                .challenge_method
                .as_ref()
                .and_then(|cm| cm.public_value().unwrap())
                .map(|s| s.to_owned())
                .unwrap_or_default();
            (challenge, method)
        } else {
            (String::new(), String::new())
        };

        Self {
            owner_id: approved_grant.grant.owner_id,
            subject: approved_grant.subject,
            client_id: approved_grant.grant.client_id,
            audience: approved_grant.audience,
            scope: approved_grant.grant.scope.to_string(),
            redirect_uri: approved_grant.grant.redirect_uri.to_string(),
            until: approved_grant.grant.until,
            nonce: approved_grant.nonce,
            pkce_extension: i64::from(pkce_extension.is_some()),
            pkce_challenge,
            pkce_challenge_method,
            code: approved_grant.code,
        }
    }

    pub fn to_grant(&self) -> ApprovedGrant {
        let mut extensions = Extensions::new();
        let mut challenge_method = None;

        if self.pkce_extension != 0 {
            let pkce = Pkce::required();
            extensions.set(&pkce, Value::Private(Some(self.pkce_challenge.clone())));
            challenge_method =
                ApprovedGrant::get_challenge_method_value(self.pkce_challenge_method.clone());
        }

        ApprovedGrant {
            grant: Grant {
                owner_id: self.owner_id.clone(),
                client_id: self.client_id.clone(),
                scope: Scope::from_str(self.scope.as_str()).unwrap(),
                redirect_uri: url::Url::from_str(self.redirect_uri.as_str()).unwrap(),
                until: self.until.clone(),
                extensions,
            },
            subject: self.subject,
            audience: self.audience.clone(),
            challenge_method,
            nonce: self.nonce.clone(),
            code: self.code.clone(),
        }
    }
}

#[derive(Clone)]
pub struct ProductOSOIDC2Authorizer {
    random_generator: Arc<Mutex<product_os_security::RandomGenerator>>,
    store: Arc<ProductOSRelationalStore>,
}

impl ProductOSOIDC2Authorizer {
    pub fn new(relational_store: Arc<ProductOSRelationalStore>) -> Self {
        Self {
            random_generator: Arc::new(Mutex::new(product_os_security::RandomGenerator::new(None))),
            store: relational_store,
        }
    }
}

impl ProductOSOIDC2Authorizer {
    pub async fn authorize(
        &self,
        mut approved_grant: ApprovedGrant,
        device_code: Option<String>,
    ) -> Result<String, ()> {
        let code = match device_code.as_ref() {
            None => {
                let c = self.random_generator.clone().lock().get_random_string(32);
                approved_grant.code = c.clone();
                c
            }
            Some(c) => c.clone(),
        };

        // Domain-separated digests bind each code to its redemption flow and
        // keep reusable authorization credentials out of the database.
        approved_grant.code = grant_code_key(&code, device_code.is_some());
        match self
            .store
            .insert(&ProductOSOIDCGrantStore::from(approved_grant).relational_insert())
            .await
        {
            Ok(_) => Ok(code),
            Err(_) => Err(()),
        }
    }

    pub async fn extract(&self, code: &str) -> Result<Option<ApprovedGrant>, ()> {
        self.extract_for_flow(code, false).await
    }

    pub async fn extract_device(&self, code: &str) -> Result<Option<ApprovedGrant>, ()> {
        self.extract_for_flow(code, true).await
    }

    async fn extract_for_flow(
        &self,
        code: &str,
        device: bool,
    ) -> Result<Option<ApprovedGrant>, ()> {
        let key = grant_code_key(code, device);
        match self
            .store
            .get_one::<ProductOSOIDCGrantStore>(&ProductOSOIDCGrantStore::relational_query_basic(
                product_os_store::Fields::All,
                Some(product_os_store::Expression::EqualTo(
                    "code".to_string(),
                    key,
                )),
            ))
            .await
        {
            Ok(res) => match res {
                None => Ok(None),
                Some(ag) => {
                    match self
                        .store
                        .delete(&ProductOSOIDCGrantStore::relational_delete(
                            Expression::EqualTo("code".to_string(), ag.code.clone()),
                            None,
                        ))
                        .await
                    {
                        Ok(result) if result.rows_affected == 1 => Ok(Some(ag.to_grant())),
                        Ok(_) => Ok(None),
                        Err(_error) => Err(()),
                    }
                }
            },
            Err(_error) => Err(()),
        }
    }
}

fn grant_code_key(code: &str, device: bool) -> String {
    let flow = if device {
        "device-v1"
    } else {
        "authorization-v1"
    };
    crate::issuer::token_digest(&format!("{flow}:{code}"))
}

#[cfg(test)]
mod security_tests {
    use super::*;
    use product_os_store::{RelationalKind, RelationalStore};

    #[tokio::test]
    #[ignore = "requires isolated PRODUCT_OS_TEST_POSTGRES_URL"]
    async fn postgres_code_has_one_winner_across_instances() {
        let url = std::env::var("PRODUCT_OS_TEST_POSTGRES_URL").unwrap();
        let mut instances = Vec::new();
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
            crate::setup_oidc_store(store.clone()).await.unwrap();
            instances.push(Arc::new(ProductOSOIDC2Authorizer::new(store)));
        }
        let grant = ApprovedGrant::new(
            Grant {
                owner_id: "pg-test-user".into(),
                client_id: Uuid::new_v4().to_string(),
                scope: Scope::from_str("openid").unwrap(),
                redirect_uri: url::Url::parse("https://client.example/callback").unwrap(),
                until: Utc::now() + chrono::Duration::minutes(5),
                extensions: Extensions::new(),
            },
            Some(Uuid::new_v4()),
            "resource".into(),
            None,
            None,
            None,
        );
        let code = instances[0].authorize(grant, None).await.unwrap();
        assert!(instances[1].extract_device(&code).await.unwrap().is_none());
        let barrier = Arc::new(tokio::sync::Barrier::new(8));
        let mut tasks = tokio::task::JoinSet::new();
        for i in 0..8 {
            let (instance, code, barrier) =
                (instances[i % 2].clone(), code.clone(), barrier.clone());
            tasks.spawn(async move {
                barrier.wait().await;
                instance.extract(&code).await.unwrap().is_some()
            });
        }
        let mut winners = 0;
        while let Some(result) = tasks.join_next().await {
            winners += usize::from(result.unwrap());
        }
        assert_eq!(winners, 1);
    }

    #[tokio::test]
    async fn codes_are_flow_bound_and_single_use() {
        let mut store = ProductOSRelationalStore::try_new(&RelationalStore {
            enabled: true,
            kind: RelationalKind::Sqlite,
            db_name: ":memory:".into(),
            ..Default::default()
        })
        .unwrap();
        store.connect().await.unwrap();
        let store = Arc::new(store);
        crate::setup_oidc_store(store.clone()).await.unwrap();
        let authorizer = ProductOSOIDC2Authorizer::new(store);
        let grant = || {
            ApprovedGrant::new(
                Grant {
                    owner_id: "user".into(),
                    client_id: "client".into(),
                    scope: Scope::from_str("openid").unwrap(),
                    redirect_uri: url::Url::parse("https://client.example/callback").unwrap(),
                    until: Utc::now() + chrono::Duration::minutes(5),
                    extensions: Extensions::new(),
                },
                Some(Uuid::new_v4()),
                "resource".into(),
                None,
                None,
                None,
            )
        };
        let code = authorizer.authorize(grant(), None).await.unwrap();
        assert!(authorizer.extract_device(&code).await.unwrap().is_none());
        assert!(authorizer.extract(&code).await.unwrap().is_some());
        assert!(authorizer.extract(&code).await.unwrap().is_none());
        let device = authorizer
            .authorize(grant(), Some("device-secret".into()))
            .await
            .unwrap();
        assert!(authorizer.extract(&device).await.unwrap().is_none());
        assert!(authorizer.extract_device(&device).await.unwrap().is_some());
        assert!(authorizer.extract_device(&device).await.unwrap().is_none());
    }
}
