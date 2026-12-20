#![cfg(feature = "postgres_relational_store")]

use product_os_store::{
    BigDecimal, DbValue, ProductOSRelationalStore, RelationalKind, RelationalStore, Statement,
};
use std::time::Instant;

/// Set PRODUCT_OS_TEST_POSTGRES_URL to run against a disposable PostgreSQL database.
#[tokio::test]
async fn decimal_casts_and_bulk_statements() {
    let Ok(url) = std::env::var("PRODUCT_OS_TEST_POSTGRES_URL") else {
        eprintln!("PostgreSQL decimal test skipped: PRODUCT_OS_TEST_POSTGRES_URL is unset");
        return;
    };
    let config = RelationalStore {
        kind: RelationalKind::Postgres,
        secure: false,
        pool_size: 1,
        connection_url: Some(url),
        ..Default::default()
    };
    let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
    store.connect().await.unwrap();
    let exact: BigDecimal = "-123456789012345678901234567890.12345678901234567890"
        .parse()
        .unwrap();
    let rows = store
        .query_statement(&Statement::new(
            "SELECT $1::numeric AS native, $2::text::numeric AS casted",
            [
                DbValue::Decimal(exact.clone()),
                DbValue::Text(exact.to_string()),
            ],
        ))
        .await
        .unwrap();
    assert_eq!(rows[0].get::<BigDecimal>("native").unwrap(), exact);
    assert_eq!(rows[0].get::<BigDecimal>("casted").unwrap(), exact);
    assert!(matches!(rows[0].value("native"), Some(DbValue::Decimal(_))));
    let nulls = store
        .query_statement(&Statement::new(
            "SELECT $1::uuid AS id, $2::numeric AS amount",
            [DbValue::Null, DbValue::Null],
        ))
        .await
        .unwrap();
    assert_eq!(nulls[0].value("id"), Some(&DbValue::Null));
    assert_eq!(nulls[0].get::<Option<BigDecimal>>("amount").unwrap(), None);

    store
        .execute_statement(&Statement::raw(
            "CREATE TEMP TABLE decimal_store_test (id bigint PRIMARY KEY, amount numeric NOT NULL)",
        ))
        .await
        .unwrap();
    let count = 1000;
    for cast in [false, true] {
        let mut sql = String::from("INSERT INTO decimal_store_test (id, amount) VALUES ");
        let mut parameters = Vec::with_capacity(count * 2);
        for i in 0..count {
            if i > 0 {
                sql.push(',');
            }
            let n = i * 2 + 1;
            sql.push_str(&format!(
                "(${n}::bigint, ${}::{})",
                n + 1,
                if cast { "text::numeric" } else { "numeric" }
            ));
            parameters.push(DbValue::I64(i as i64));
            parameters.push(if cast {
                DbValue::Text(exact.to_string())
            } else {
                DbValue::Decimal(exact.clone())
            });
        }
        let statement = Statement::new(sql, parameters);
        let mut timings = Vec::new();
        for round in 0..6 {
            let start = Instant::now();
            let result = store.execute_statement(&statement).await.unwrap();
            if round > 0 {
                timings.push(start.elapsed());
            }
            assert_eq!(result.rows_affected, count as u64);
            let rows = store
                .query_statement(&Statement::raw(
                    "SELECT amount FROM decimal_store_test ORDER BY id",
                ))
                .await
                .unwrap();
            assert_eq!(rows.len(), count);
            assert!(rows
                .iter()
                .all(|row| row.get::<BigDecimal>("amount").unwrap() == exact));
            store
                .execute_statement(&Statement::raw("DELETE FROM decimal_store_test"))
                .await
                .unwrap();
        }
        timings.sort();
        eprintln!(
            "bulk {count} rows, text_cast={cast}, median of 5: {:?}",
            timings[timings.len() / 2]
        );
    }
    let statements = [
        Statement::new(
            "INSERT INTO decimal_store_test VALUES ($1, $2)",
            [DbValue::I64(1), DbValue::Decimal(exact)],
        ),
        Statement::raw("INSERT INTO decimal_store_test VALUES (1, 0)"),
    ];
    assert!(store.transaction_statements(&statements).await.is_err());
    let rows = store
        .query_statement(&Statement::raw("SELECT id FROM decimal_store_test"))
        .await
        .unwrap();
    assert!(rows.is_empty());
    store.disconnect().await.unwrap();
}
