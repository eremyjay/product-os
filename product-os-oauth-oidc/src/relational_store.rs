//! OIDC Relational Store Setup
//!
//! Provides database setup utilities for OIDC storage tables.

use crate::issuer::remove_legacy_token_rows;
use crate::registrar::migrate_legacy_client_secrets;
use crate::{
    ProductOSOIDCApplicationStore, ProductOSOIDCClientStore, ProductOSOIDCGrantStore,
    ProductOSOIDCRefreshHistoryStore, ProductOSOIDCScopeStore, ProductOSOIDCTokenStore,
    ProductOSOIDCTransactionStore,
};
use product_os_store::{
    Action, ProductOSRelationalObject, ProductOSRelationalStore, ProductOSStoreError,
};
use std::sync::Arc;

/// Set up the OIDC database tables in the relational store.
pub async fn setup_oidc_store(
    store: Arc<ProductOSRelationalStore>,
) -> Result<(), Box<dyn std::error::Error>> {
    // Keep this in the OAuth package rather than asking every consuming service
    // to duplicate its persistence schema. The relational object definitions are
    // intentionally backend-neutral, so the exact same authority data can live
    // in local SQLite or a production relational backend.
    let actions = || Some(vec![Action::DoNothingIfExists]);
    let instructions = [
        ProductOSOIDCApplicationStore::default().relational_create(None, actions(), None),
        ProductOSOIDCClientStore::default().relational_create(None, actions(), None),
        ProductOSOIDCGrantStore::default().relational_create(None, actions(), None),
        ProductOSOIDCTransactionStore::default().relational_create(None, actions(), None),
        ProductOSOIDCTokenStore::default().relational_create(None, actions(), None),
        ProductOSOIDCRefreshHistoryStore::default().relational_create(None, actions(), None),
        ProductOSOIDCScopeStore::default().relational_create(None, actions(), None),
    ];

    for instruction in instructions {
        store.create(&instruction).await?;
    }

    // `relational_create` intentionally has no implicit ALTER semantics. Keep
    // the one additive migration owned by this package so upgrading a local
    // SQLite authority (or a production PostgreSQL authority) does not make
    // every pre-existing token row unreadable. A legacy refresh token without
    // an expiry is treated as expired by the issuer, which fails closed.
    add_column_if_missing(
        &store,
        "ProductOSOIDCTokenStore",
        "refresh_until",
        "TIMESTAMP NULL",
    )
    .await?;
    add_column_if_missing(
        &store,
        "ProductOSOIDCTokenStore",
        "refresh_family_id",
        "TEXT NULL",
    )
    .await?;
    store
        .execute_raw("CREATE UNIQUE INDEX IF NOT EXISTS productos_oidc_refresh_history_hash_idx ON ProductOSOIDCRefreshHistoryStore (refresh_hash)")
        .await?;
    let expired_before = chrono::Utc::now().to_rfc3339();
    store
        .execute_raw(&format!(
            "DELETE FROM ProductOSOIDCRefreshHistoryStore WHERE refresh_until <= '{}'",
            expired_before.replace('\'', "''")
        ))
        .await?;
    add_column_if_missing(
        &store,
        "ProductOSOIDCClientStore",
        "registration_source",
        "TEXT NOT NULL DEFAULT 'static'",
    )
    .await?;
    add_column_if_missing(
        &store,
        "ProductOSOIDCClientStore",
        "redirect_uris_json",
        "TEXT NULL",
    )
    .await?;
    migrate_legacy_client_secrets(&store).await?;
    remove_legacy_token_rows(&store).await?;
    Ok(())
}

// Table and column names are internal constants supplied by the migrations.
pub(crate) async fn column_exists(
    store: &ProductOSRelationalStore,
    table: &str,
    column: &str,
) -> Result<bool, ProductOSStoreError> {
    let query = match store.kind() {
        "sqlite" => format!("PRAGMA table_info({table})"),
        "postgres" => format!(
            "SELECT attname::text AS name FROM pg_attribute WHERE attrelid = to_regclass('{table}') AND attnum > 0 AND NOT attisdropped"
        ),
        "sink" => return Ok(false),
        _ => return Err(ProductOSStoreError::UnsupportedFeature("Unsupported OIDC schema backend".into())),
    };
    for row in store.get_raw(&query).await? {
        if row.get::<String>("name")?.eq_ignore_ascii_case(column) {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn add_column_if_missing(
    store: &ProductOSRelationalStore,
    table: &str,
    column: &str,
    definition: &str,
) -> Result<(), ProductOSStoreError> {
    let if_not_exists = match store.kind() {
        "postgres" => " IF NOT EXISTS",
        "sqlite" => {
            if column_exists(store, table, column).await? {
                return Ok(());
            }
            ""
        }
        "sink" => return Ok(()),
        _ => {
            return Err(ProductOSStoreError::UnsupportedFeature(
                "Unsupported OIDC schema backend".into(),
            ))
        }
    };
    store
        .execute_raw(&format!(
            "ALTER TABLE {table} ADD COLUMN{if_not_exists} {column} {definition}"
        ))
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{column_exists, setup_oidc_store};
    use product_os_log_trace::{EmitError, Event, EventHook, LogTrace};
    use product_os_store::{ProductOSRelationalStore, RelationalKind, RelationalStore};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Failures(Mutex<Vec<String>>);

    impl EventHook for Failures {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            let code = event.descriptor.code.as_str();
            if code == "product_os.store.operation.failed"
                || code == "product_os.store.operation.rejected"
            {
                self.0.lock().unwrap().push(code.to_owned());
            }
            Ok(())
        }
    }

    async fn sqlite_store() -> (Arc<ProductOSRelationalStore>, Arc<Failures>) {
        let config = RelationalStore {
            enabled: true,
            kind: RelationalKind::Sqlite,
            db_name: ":memory:".to_string(),
            ..Default::default()
        };
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        let failures = Arc::new(Failures::default());
        store.set_log_trace(LogTrace::from_arc(failures.clone()));
        store.connect().await.unwrap();
        (Arc::new(store), failures)
    }

    #[tokio::test]
    async fn sqlite_schema_setup_is_repeatable_without_store_failures() {
        let (store, failures) = sqlite_store().await;
        setup_oidc_store(store.clone()).await.unwrap();
        setup_oidc_store(store).await.unwrap();
        assert!(failures.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn sqlite_upgrades_existing_schema_without_store_failures() {
        let (store, failures) = sqlite_store().await;
        setup_oidc_store(store.clone()).await.unwrap();
        for sql in [
            "ALTER TABLE ProductOSOIDCTokenStore DROP COLUMN refresh_until",
            "ALTER TABLE ProductOSOIDCTokenStore DROP COLUMN refresh_family_id",
            "ALTER TABLE ProductOSOIDCClientStore DROP COLUMN registration_source",
            "ALTER TABLE ProductOSOIDCClientStore DROP COLUMN redirect_uris_json",
            "ALTER TABLE ProductOSOIDCClientStore ADD COLUMN client_key TEXT",
        ] {
            store.execute_raw(sql).await.unwrap();
        }
        setup_oidc_store(store.clone()).await.unwrap();
        setup_oidc_store(store.clone()).await.unwrap();
        for (table, column) in [
            ("ProductOSOIDCTokenStore", "refresh_until"),
            ("ProductOSOIDCTokenStore", "refresh_family_id"),
            ("ProductOSOIDCClientStore", "registration_source"),
            ("ProductOSOIDCClientStore", "redirect_uris_json"),
            ("ProductOSOIDCClientStore", "client_key"),
        ] {
            assert!(column_exists(&store, table, column).await.unwrap());
        }
        assert!(failures.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn genuine_migration_failure_is_returned() {
        let (store, failures) = sqlite_store().await;
        store.execute_raw("CREATE TABLE ProductOSOIDCRefreshHistoryStore (refresh_hash TEXT, refresh_until TEXT)").await.unwrap();
        store.execute_raw("INSERT INTO ProductOSOIDCRefreshHistoryStore VALUES ('duplicate', '2099'), ('duplicate', '2099')").await.unwrap();
        assert!(setup_oidc_store(store).await.is_err());
        assert!(!failures.0.lock().unwrap().is_empty());
    }

    #[tokio::test]
    #[ignore = "requires a disposable PostgreSQL database in PRODUCT_OS_TEST_POSTGRES_URL"]
    async fn postgres_schema_upgrades_and_repeats_without_store_failures() {
        let config = RelationalStore {
            enabled: true,
            kind: RelationalKind::Postgres,
            connection_url: Some(std::env::var("PRODUCT_OS_TEST_POSTGRES_URL").unwrap()),
            ..Default::default()
        };
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        let failures = Arc::new(Failures::default());
        store.set_log_trace(LogTrace::from_arc(failures.clone()));
        store.connect().await.unwrap();
        let store = Arc::new(store);
        setup_oidc_store(store.clone()).await.unwrap();
        for sql in [
            "ALTER TABLE ProductOSOIDCTokenStore DROP COLUMN refresh_until",
            "ALTER TABLE ProductOSOIDCTokenStore DROP COLUMN refresh_family_id",
            "ALTER TABLE ProductOSOIDCClientStore DROP COLUMN registration_source",
            "ALTER TABLE ProductOSOIDCClientStore DROP COLUMN redirect_uris_json",
            "ALTER TABLE ProductOSOIDCClientStore ADD COLUMN client_key TEXT",
        ] {
            store.execute_raw(sql).await.unwrap();
        }
        setup_oidc_store(store.clone()).await.unwrap();
        setup_oidc_store(store.clone()).await.unwrap();
        for (table, column) in [
            ("ProductOSOIDCTokenStore", "refresh_until"),
            ("ProductOSOIDCTokenStore", "refresh_family_id"),
            ("ProductOSOIDCClientStore", "registration_source"),
            ("ProductOSOIDCClientStore", "redirect_uris_json"),
        ] {
            assert!(column_exists(&store, table, column).await.unwrap());
        }
        assert!(failures.0.lock().unwrap().is_empty());
    }
}
