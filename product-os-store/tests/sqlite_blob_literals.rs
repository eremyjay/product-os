#![cfg(feature = "sqlite_relational_store")]

use product_os_store::{
    Expression, Fields, Instruction, ProductOSRelationalStorageType, ProductOSRelationalStore,
    RelationalKind, RelationalStore, Statement, Value,
};

fn insert(bytes: Vec<u8>) -> Instruction {
    Instruction::Insert(
        "blobs".into(),
        Fields::SpecificString(vec!["payload".into()]),
        vec![Value::ByteArray(bytes)],
        None,
    )
}

#[test]
fn byte_literals_are_specific_to_the_database_dialect() {
    let instruction = insert(vec![0, 0x27, 0x5c, 0xff]);
    let sqlite = ProductOSRelationalStore::get_instruction(
        &instruction,
        ProductOSRelationalStorageType::Sqlite,
    )
    .unwrap();
    assert!(sqlite.contains("X'00275cff'"), "{sqlite}");
    let postgres = ProductOSRelationalStore::get_instruction(
        &instruction,
        ProductOSRelationalStorageType::Postgres,
    )
    .unwrap();
    assert!(postgres.contains(r"E'\\x00275cff'"), "{postgres}");
}

#[tokio::test]
async fn generated_blob_inserts_round_trip_empty_and_arbitrary_bytes() {
    let mut store = ProductOSRelationalStore::try_new(&RelationalStore {
        kind: RelationalKind::Sqlite,
        db_name: ":memory:".into(),
        pool_size: 1,
        ..Default::default()
    })
    .unwrap();
    store.connect().await.unwrap();
    store
        .execute_statement(&Statement::raw(
            "CREATE TABLE blobs (payload BLOB NOT NULL)",
        ))
        .await
        .unwrap();
    let values = [vec![], vec![0, 0x27, 0x5c, 0xff], (0..=255).collect()];
    for bytes in &values {
        store.insert(&insert(bytes.clone())).await.unwrap();
    }
    let rows = store
        .query_statement(&Statement::raw("SELECT payload FROM blobs ORDER BY rowid"))
        .await
        .unwrap();
    assert_eq!(rows.len(), values.len());
    for (row, expected) in rows.iter().zip(values) {
        assert_eq!(row.get::<Vec<u8>>("payload").unwrap(), expected);
    }
    let update = Instruction::Update(
        "blobs".into(),
        Fields::SpecificString(vec!["payload".into()]),
        vec![Value::ByteArray(vec![0xab, 0xcd])],
        None,
        Expression::EqualTo("rowid".into(), "1".into()),
        None,
    );
    store.update(&update).await.unwrap();
    let rows = store
        .query_statement(&Statement::raw("SELECT payload FROM blobs ORDER BY rowid"))
        .await
        .unwrap();
    assert_eq!(rows[0].get::<Vec<u8>>("payload").unwrap(), vec![0xab, 0xcd]);
}
