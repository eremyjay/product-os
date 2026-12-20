//! Verify both SQLite drivers use the bundled, patched SQLite engine.

#![cfg(all(
    feature = "rusqlite_relational_store",
    feature = "sqlite_relational_store"
))]

#[tokio::test]
async fn sqlite_drivers_use_patched_engine() {
    let connection = rusqlite::Connection::open_in_memory().unwrap();
    let sync_version: String = connection
        .query_row("SELECT sqlite_version()", [], |row| row.get(0))
        .unwrap();

    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    let async_version: String = sqlx::query_scalar("SELECT sqlite_version()")
        .fetch_one(&pool)
        .await
        .unwrap();

    assert_eq!(sync_version, async_version);
    let mut parts = sync_version
        .split('.')
        .map(|part| part.parse::<u32>().unwrap());
    let version = (
        parts.next().unwrap(),
        parts.next().unwrap(),
        parts.next().unwrap(),
    );
    assert!(
        version >= (3, 54, 0),
        "SQLite {sync_version} is older than the security fix"
    );
}

#[test]
fn row_positions_preserve_result_order_and_duplicate_names() {
    use product_os_store::{DbValue, Row};

    let row = Row::new([
        ("z", DbValue::I64(1)),
        ("a", DbValue::I64(2)),
        ("z", DbValue::I64(3)),
    ]);
    assert_eq!(row.try_get::<i64>(0).unwrap(), 1);
    assert_eq!(row.try_get::<i64>(1).unwrap(), 2);
    assert_eq!(row.try_get::<i64>(2).unwrap(), 3);
    assert_eq!(row.try_get::<i64>("z").unwrap(), 1);
    assert!(row.try_get::<i64>(3).is_err());
}
