use product_os_store::{
    BigDecimal, DbValue, FromStoreRow, ProductOSRelationalObject, ProductOSRelationalStorageType,
    ProductOSRelationalStore, Row, Value,
};
use product_os_store_macros::ProductOSRelational;

#[derive(Default, ProductOSRelational)]
struct Amount {
    amount: BigDecimal,
    optional: Option<product_os_store::BigDecimal>,
}

#[test]
fn exact_decimal_derive_maps_columns_values_and_rows() {
    let exact: BigDecimal = "12345678901234567890.12345678901234567890".parse().unwrap();
    let amount = Amount {
        amount: exact.clone(),
        optional: Some(exact.clone()),
    };
    let create = ProductOSRelationalStore::get_instruction(
        &amount.relational_create(None, None, None),
        ProductOSRelationalStorageType::Postgres,
    )
    .unwrap();
    assert!(create.contains("NUMERIC"));
    let insert = amount.relational_insert();
    let sqlite_insert =
        ProductOSRelationalStore::get_instruction(&insert, ProductOSRelationalStorageType::Sqlite)
            .unwrap();
    assert!(sqlite_insert.contains(&format!("'{exact}'")));
    let sqlite_create = ProductOSRelationalStore::get_instruction(
        &amount.relational_create(None, None, None),
        ProductOSRelationalStorageType::Sqlite,
    )
    .unwrap();
    assert!(sqlite_create.contains("TEXT"));
    if let product_os_store::Instruction::Insert(_, _, values, _) = &insert {
        assert!(matches!(&values[0], Value::Numeric(value) if value == &exact));
        assert!(matches!(&values[1], Value::Numeric(value) if value == &exact));
    } else {
        panic!("expected insert");
    }
    let row = Row::new([
        ("amount", DbValue::Decimal(exact.clone())),
        ("optional", DbValue::Null),
    ]);
    let decoded = Amount::from_store_row(&row).unwrap();
    assert_eq!(decoded.amount, exact);
    assert!(decoded.optional.is_none());
}
