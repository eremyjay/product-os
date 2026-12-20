#![cfg(feature = "sqlite_relational_store")]

use product_os_store::{
    BigDecimal, DbValue, ProductOSRelationalStore, RelationalKind, RelationalStore, Statement,
};

#[tokio::test]
async fn bound_decimal_text_roundtrip_and_rollback() {
    let config = RelationalStore {
        kind: RelationalKind::Sqlite,
        db_name: ":memory:".into(),
        pool_size: 1,
        ..Default::default()
    };
    let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
    store.connect().await.unwrap();
    store
        .execute_statement(&Statement::raw(
            "CREATE TABLE amounts (id INTEGER PRIMARY KEY, amount TEXT NOT NULL)",
        ))
        .await
        .unwrap();
    let exact: BigDecimal = "12345678901234567890.12345678901234567890".parse().unwrap();
    let insert = Statement::new(
        "INSERT INTO amounts VALUES (?1, ?2)",
        [DbValue::I64(1), DbValue::Decimal(exact.clone())],
    );
    store.execute_statement(&insert).await.unwrap();
    let rows = store
        .query_statement(&Statement::raw("SELECT amount FROM amounts"))
        .await
        .unwrap();
    assert_eq!(rows[0].get::<BigDecimal>("amount").unwrap(), exact);

    let statements = [
        Statement::new(
            "INSERT INTO amounts VALUES (?1, ?2)",
            [DbValue::I64(2), DbValue::Decimal(exact)],
        ),
        insert,
    ];
    assert!(store.transaction_statements(&statements).await.is_err());
    let rows = store
        .query_statement(&Statement::raw("SELECT id FROM amounts"))
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    store.disconnect().await.unwrap();
}
