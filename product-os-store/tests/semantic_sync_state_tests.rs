//! Semantic sync-state schema via the relational SQLite store (raw SQL).

#![cfg(feature = "sqlx_sqlite_relational_store")]

use product_os_store::{ProductOSRelationalStore, RelationalKind, RelationalStore, Row};

fn sql_str(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn row_get_string(row: &Row, column: &str) -> Option<String> {
    row.get(column).ok()
}

#[tokio::test]
async fn relational_sqlite_semantic_tables_round_trip() {
    let config = RelationalStore {
        enabled: true,
        kind: RelationalKind::Sqlite,
        host: String::new(),
        port: 0,
        secure: false,
        db_name: ":memory:".to_string(),
        username: None,
        password: None,
        pool_size: 2,
        default_limit: 100,
        default_offset: 0,
        prefix: None,
        connection_url: None,
    };

    let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
    store.connect().await.unwrap();

    store
        .execute_raw(
            "CREATE TABLE IF NOT EXISTS semantic_cursors (
              source TEXT PRIMARY KEY,
              cursor_json TEXT NOT NULL,
              updated_at INTEGER NOT NULL
            )",
        )
        .await
        .unwrap();

    store
        .execute_raw(&format!(
            "INSERT INTO semantic_cursors(source, cursor_json, updated_at) \
                 VALUES ({}, {}, 1)",
            sql_str("src-a"),
            sql_str(r#"{"v":1}"#)
        ))
        .await
        .unwrap();

    let row = store
        .get_one_raw(&format!(
            "SELECT cursor_json FROM semantic_cursors WHERE source = {}",
            sql_str("src-a")
        ))
        .await
        .unwrap()
        .expect("row");

    assert_eq!(
        row_get_string(&row, "cursor_json").as_deref(),
        Some(r#"{"v":1}"#)
    );
}
