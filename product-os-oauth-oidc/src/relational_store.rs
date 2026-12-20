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
use product_os_store::{ProductOSRelationalObject, ProductOSRelationalStore};
use std::sync::Arc;

/// Set up the OIDC database tables in the relational store.
pub async fn setup_oidc_store(
    store: Arc<ProductOSRelationalStore>,
) -> Result<(), Box<dyn std::error::Error>> {
    // Keep this in the OAuth package rather than asking every consuming service
    // to duplicate its persistence schema. The relational object definitions are
    // intentionally backend-neutral, so the exact same authority data can live
    // in local SQLite or a production relational backend.
    let instructions = [
        ProductOSOIDCApplicationStore::default().relational_create(None, None, None),
        ProductOSOIDCClientStore::default().relational_create(None, None, None),
        ProductOSOIDCGrantStore::default().relational_create(None, None, None),
        ProductOSOIDCTransactionStore::default().relational_create(None, None, None),
        ProductOSOIDCTokenStore::default().relational_create(None, None, None),
        ProductOSOIDCRefreshHistoryStore::default().relational_create(None, None, None),
        ProductOSOIDCScopeStore::default().relational_create(None, None, None),
    ];

    for instruction in instructions {
        if let Err(error) = store.create(&instruction).await {
            // Schema setup runs at every daemon start. Both SQLite and
            // PostgreSQL report an existing table as an error, while any other
            // failure (permissions, malformed schema, a disconnected store)
            // must remain visible to the caller.
            if !is_existing_table(&error.to_string()) {
                return Err(Box::new(error));
            }
        }
    }

    // `relational_create` intentionally has no implicit ALTER semantics. Keep
    // the one additive migration owned by this package so upgrading a local
    // SQLite authority (or a production PostgreSQL authority) does not make
    // every pre-existing token row unreadable. A legacy refresh token without
    // an expiry is treated as expired by the issuer, which fails closed.
    if let Err(error) = store
        .execute_raw("ALTER TABLE ProductOSOIDCTokenStore ADD COLUMN refresh_until TIMESTAMP NULL")
        .await
    {
        if !is_existing_column(&error.to_string()) {
            return Err(Box::new(error));
        }
    }
    if let Err(error) = store
        .execute_raw("ALTER TABLE ProductOSOIDCTokenStore ADD COLUMN refresh_family_id TEXT NULL")
        .await
    {
        if !is_existing_column(&error.to_string()) {
            return Err(Box::new(error));
        }
    }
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
    if let Err(error) = store
        .execute_raw("ALTER TABLE ProductOSOIDCClientStore ADD COLUMN registration_source TEXT NOT NULL DEFAULT 'static'")
        .await
    {
        if !is_existing_column(&error.to_string()) {
            return Err(Box::new(error));
        }
    }
    if let Err(error) = store
        .execute_raw("ALTER TABLE ProductOSOIDCClientStore ADD COLUMN redirect_uris_json TEXT NULL")
        .await
    {
        if !is_existing_column(&error.to_string()) {
            return Err(Box::new(error));
        }
    }
    migrate_legacy_client_secrets(&store).await?;
    remove_legacy_token_rows(&store).await?;
    Ok(())
}

// Driver messages are used only to recognize the specific idempotent schema
// outcomes. Other errors, including missing relations and duplicate data,
// must remain visible to the caller.
fn is_existing_table(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains("already exists")
        && (message.contains("table ") || message.contains("relation "))
}

fn is_existing_column(message: &str) -> bool {
    let message = message.to_ascii_lowercase();
    message.contains("duplicate column name:")
        || (message.contains("column ") && message.contains("already exists"))
}

#[cfg(test)]
mod tests {
    use super::{is_existing_column, is_existing_table, setup_oidc_store};
    use product_os_store::{ProductOSRelationalStore, RelationalKind, RelationalStore};
    use std::sync::Arc;

    #[test]
    fn schema_idempotency_does_not_hide_other_failures() {
        assert!(is_existing_table("table example already exists"));
        assert!(is_existing_table("relation \"example\" already exists"));
        assert!(is_existing_column("duplicate column name: example"));
        assert!(is_existing_column("column \"example\" already exists"));
        for error in [
            "relation \"example\" does not exist",
            "duplicate key value violates unique constraint",
            "permission denied for table example",
            "schema does not exist",
        ] {
            assert!(!is_existing_table(error), "{error}");
            assert!(!is_existing_column(error), "{error}");
        }
    }

    #[tokio::test]
    async fn sqlite_schema_setup_is_repeatable() {
        let config = RelationalStore {
            enabled: true,
            kind: RelationalKind::Sqlite,
            db_name: ":memory:".to_string(),
            ..Default::default()
        };
        let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
        store.connect().await.unwrap();
        let store = Arc::new(store);

        setup_oidc_store(store.clone()).await.unwrap();
        setup_oidc_store(store).await.unwrap();
    }
}
