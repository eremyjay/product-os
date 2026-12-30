#![cfg(feature = "sqlite_relational_store")]

use product_os_content::{setup_content_store, ProductOSContentAsset, ProductOSContentSite};
use product_os_store::{
    ProductOSRelationalObject, ProductOSRelationalStore, RelationalKind, RelationalStore,
};
use std::sync::Arc;

#[tokio::test]
async fn sqlite_setup_rebuilds_unique_site_path_index_idempotently() {
    let mut store = ProductOSRelationalStore::try_new(&RelationalStore {
        enabled: true,
        kind: RelationalKind::Sqlite,
        db_name: ":memory:".into(),
        pool_size: 1,
        ..Default::default()
    })
    .unwrap();
    store.connect().await.unwrap();
    let store = Arc::new(store);
    setup_content_store(store.clone()).await.unwrap();
    store
        .transaction_raw(&[
            "DROP INDEX site_content_asset".into(),
            "CREATE INDEX site_content_asset ON ProductOSContentAssets (path)".into(),
        ])
        .await
        .unwrap();
    setup_content_store(store.clone()).await.unwrap();
    let index = store
        .get_raw(
            "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = 'site_content_asset'",
        )
        .await
        .unwrap();
    assert_eq!(index.len(), 1);
    let sql: String = index[0].get("sql").unwrap();
    assert!(sql.contains("CREATE UNIQUE INDEX"), "{sql}");
    let columns = store
        .get_raw("PRAGMA index_info('site_content_asset')")
        .await
        .unwrap();
    let names: Vec<String> = columns.iter().map(|row| row.get("name").unwrap()).collect();
    assert_eq!(names, ["path", "site"]);
    setup_content_store(store.clone()).await.unwrap();

    let site = ProductOSContentSite {
        identifier: uuid::Uuid::new_v4(),
        domain: "example.test".into(),
        base_path: "/".into(),
    };
    store.insert(&site.relational_insert()).await.unwrap();
    let first = ProductOSContentAsset {
        identifier: uuid::Uuid::new_v4(),
        site: site.identifier,
        reference: "first".into(),
        path: "/same".into(),
        ..Default::default()
    };
    store.insert(&first.relational_insert()).await.unwrap();
    let duplicate = ProductOSContentAsset {
        identifier: uuid::Uuid::new_v4(),
        site: site.identifier,
        reference: "second".into(),
        path: "/same".into(),
        ..Default::default()
    };
    assert!(store.insert(&duplicate.relational_insert()).await.is_err());

    // Existing duplicate data must not leave the previous index dropped when
    // rebuilding the unique index fails.
    store
        .transaction_raw(&[
            "DROP INDEX site_content_asset".into(),
            "CREATE INDEX site_content_asset ON ProductOSContentAssets (path)".into(),
        ])
        .await
        .unwrap();
    store.insert(&duplicate.relational_insert()).await.unwrap();
    assert!(setup_content_store(store.clone()).await.is_err());
    let index = store
        .get_raw(
            "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = 'site_content_asset'",
        )
        .await
        .unwrap();
    let sql: String = index[0].get("sql").unwrap();
    assert!(sql.starts_with("CREATE INDEX"), "{sql}");
    store
        .execute_raw("DELETE FROM ProductOSContentAssets WHERE reference = 'second'")
        .await
        .unwrap();
    setup_content_store(store).await.unwrap();
}
