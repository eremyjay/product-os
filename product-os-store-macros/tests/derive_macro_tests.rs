//! Tests for the ProductOSRelational derive macro
//!
//! These tests verify that the derive macro correctly generates implementations
//! for all supported field types and attributes.

use product_os_store::ProductOSRelationalObject;
use product_os_store_macros::ProductOSRelational;
use serde_json::Value;
use uuid::Uuid;

mod test_helpers;

/// Test basic struct derivation
#[test]
fn test_basic_derive() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct User {
        id: i32,
        name: String,
        active: bool,
    }

    let user = User::default();
    // If this compiles, the derive macro worked
    let _instruction = user.relational_insert();
}

/// Test struct with primary key attribute
#[test]
fn test_primary_key_attribute() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct User {
        #[primary_key]
        id: i32,
        name: String,
    }

    let user = User::default();
    let instruction = user.relational_create(None, None, None);
    // Should compile and generate proper constraints
    let _ = instruction;
}

/// Test struct with foreign key attribute
#[test]
fn test_foreign_key_attribute() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct Post {
        id: i32,
        #[foreign_key]
        user_id: i32,
        title: String,
    }

    let post = Post::default();
    let instruction = post.relational_create(None, None, None);
    let _ = instruction;
}

/// Test struct with not_null attribute
#[test]
fn test_not_null_attribute() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct User {
        id: i32,
        #[not_null]
        email: String,
    }

    let user = User::default();
    let instruction = user.relational_create(None, None, None);
    let _ = instruction;
}

/// Test struct with unique attribute
#[test]
fn test_unique_attribute() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct User {
        id: i32,
        #[unique]
        email: String,
    }

    let user = User::default();
    let instruction = user.relational_create(None, None, None);
    let _ = instruction;
}

/// Test struct with multiple attributes on one field
#[test]
fn test_multiple_attributes() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct User {
        #[primary_key]
        #[not_null]
        #[unique]
        id: i32,
        name: String,
    }

    let user = User::default();
    let instruction = user.relational_create(None, None, None);
    let _ = instruction;
}

/// Test boolean field type
#[test]
fn test_bool_field() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct Flag {
        id: i32,
        enabled: bool,
        active: Option<bool>,
    }

    let flag = Flag::default();
    let instruction = flag.relational_insert();
    let _ = instruction;
}

/// Test String field types
#[test]
fn test_string_field() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct Text {
        id: i32,
        name: String,
        description: Option<String>,
    }

    let text = Text::default();
    let instruction = text.relational_insert();
    let _ = instruction;
}

/// Test u8 field type
#[test]
fn test_u8_field() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct ByteData {
        id: i32,
        byte_val: u8,
        optional_byte: Option<u8>,
    }

    let data = ByteData::default();
    let instruction = data.relational_insert();
    let _ = instruction;
}

/// Test u16 field type
#[test]
fn test_u16_field() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct SmallInt {
        id: i32,
        value: u16,
        optional_value: Option<u16>,
    }

    let data = SmallInt::default();
    let instruction = data.relational_insert();
    let _ = instruction;
}

/// Test u32 field type
#[test]
fn test_u32_field() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct IntData {
        id: i32,
        value: u32,
        optional_value: Option<u32>,
    }

    let data = IntData::default();
    let instruction = data.relational_insert();
    let _ = instruction;
}

/// Test i16 field type
#[test]
fn test_i16_field() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct SmallInt {
        id: i32,
        value: i16,
        optional_value: Option<i16>,
    }

    let data = SmallInt::default();
    let instruction = data.relational_insert();
    let _ = instruction;
}

/// Test i32 field type
#[test]
fn test_i32_field() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct IntData {
        id: i32,
        value: i32,
        optional_value: Option<i32>,
    }

    let data = IntData::default();
    let instruction = data.relational_insert();
    let _ = instruction;
}

/// Test i64 field type
#[test]
fn test_i64_field() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct BigInt {
        id: i32,
        value: i64,
        optional_value: Option<i64>,
    }

    let data = BigInt::default();
    let instruction = data.relational_insert();
    let _ = instruction;
}

/// Test f32 field type
#[test]
fn test_f32_field() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct FloatData {
        id: i32,
        value: f32,
        optional_value: Option<f32>,
    }

    let data = FloatData::default();
    let instruction = data.relational_insert();
    let _ = instruction;
}

/// Test f64 field type
#[test]
fn test_f64_field() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct DoubleData {
        id: i32,
        value: f64,
        optional_value: Option<f64>,
    }

    let data = DoubleData::default();
    let instruction = data.relational_insert();
    let _ = instruction;
}

/// Test Vec<u8> field type (bytea)
#[test]
fn test_vec_u8_field() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct BinaryData {
        id: i32,
        data: Vec<u8>,
        optional_data: Option<Vec<u8>>,
    }

    let data = BinaryData::default();
    let instruction = data.relational_insert();
    let _ = instruction;
}

/// Test Vec<T> field types (stored as JSON)
#[test]
fn test_vec_generic_field() {
    #[derive(ProductOSRelational, Debug, Default, serde::Serialize, serde::Deserialize)]
    struct ListData {
        id: i32,
        tags: Vec<String>,
        numbers: Vec<i32>,
    }

    let data = ListData::default();
    let instruction = data.relational_insert();
    let _ = instruction;
}

// Test DateTime field type
// NOTE: Commented out due to generated code bug with product_os_store::types
// #[test]
// fn test_datetime_field() {
//     #[derive(ProductOSRelational, Debug)]
//     struct TimeData {
//         id: i32,
//         created_at: DateTime<Utc>,
//     }
// }

/// Test Uuid field type
#[test]
fn test_uuid_field() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct UuidData {
        id: i32,
        uuid: Uuid,
        optional_uuid: Option<Uuid>,
    }

    let data = UuidData::default();
    let instruction = data.relational_insert();
    let _ = instruction;
}

/// Test serde_json::Value field type
#[test]
fn test_json_value_field() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct JsonData {
        id: i32,
        data: Value,
        optional_data: Option<Value>,
    }

    let data = JsonData::default();
    let instruction = data.relational_insert();
    let _ = instruction;
}

/// Test custom type (stored as JSON)
#[test]
fn test_custom_type_field() {
    #[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
    struct CustomType {
        field1: String,
        field2: i32,
    }

    #[derive(ProductOSRelational, Debug, Default)]
    struct CustomData {
        id: i32,
        custom: CustomType,
        optional_custom: Option<CustomType>,
    }

    let data = CustomData::default();
    let instruction = data.relational_insert();
    let _ = instruction;
}

/// Test all relational methods are generated
#[test]
fn test_all_methods_generated() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct Complete {
        id: i32,
        name: String,
    }

    let obj = Complete::default();

    // Test that all trait methods compile
    obj.relational_test();
    let _create = obj.relational_create(None, None, None);
    let _alter = obj.relational_alter(None, None);
    let _drop = obj.relational_drop(None);
    let _insert = obj.relational_insert();

    use product_os_store::Expression;
    let condition = Expression::EqualTo("id".to_string(), "1".to_string());
    let _update = obj.relational_update(condition.clone(), None);

    // Static methods
    use product_os_store::Fields;
    let _query_basic = Complete::relational_query_basic(Fields::All, Some(condition.clone()));
    let _query = Complete::relational_query(Fields::All, Some(condition.clone()), None, None, None);
    let _query_advanced = Complete::relational_query_advanced(
        Fields::All,
        None,
        Some(condition.clone()),
        None,
        None,
        None,
    );
    let _query_all = Complete::relational_query_all();
    let _delete = Complete::relational_delete(condition.clone(), None);
    let _update_custom =
        Complete::relational_update_custom(Fields::All, vec![], condition.clone(), None);

    use product_os_store::{Action, Target};
    let _upsert = obj.relational_upsert(
        Target::Constraint("id".to_string()),
        Action::DoUpdateIfExists,
    );
}

/// Test Option types generate nullable fields
#[test]
fn test_option_types() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct Optional {
        id: i32,
        optional_string: Option<String>,
        optional_int: Option<i32>,
        optional_bool: Option<bool>,
        optional_float: Option<f64>,
    }

    let obj = Optional::default();
    let instruction = obj.relational_create(None, None, None);
    let _ = instruction;
}

/// Derived relational objects translate the driver-neutral Store row format.
#[test]
fn test_from_store_row_translates_supported_values() {
    #[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Metadata {
        labels: Vec<String>,
    }

    #[derive(ProductOSRelational, Debug, Default)]
    struct Record {
        id: i32,
        name: String,
        enabled: bool,
        score: f64,
        payload: Vec<u8>,
        metadata: Metadata,
        optional_name: Option<String>,
        optional_metadata: Option<Metadata>,
        created_at: chrono::DateTime<chrono::Utc>,
        owner_id: uuid::Uuid,
        json: serde_json::Value,
    }

    use product_os_store::{DbValue, FromStoreRow, Row};
    let owner_id = uuid::Uuid::new_v4();
    let created_at = chrono::Utc::now();
    let row = Row::new([
        ("id", DbValue::I64(42)),
        ("name", DbValue::Text("neutral row".into())),
        ("enabled", DbValue::Bool(true)),
        ("score", DbValue::F64(4.5)),
        ("payload", DbValue::Bytes(vec![1, 2, 3])),
        (
            "metadata",
            DbValue::Json(serde_json::json!({"labels": ["rust", "store"]})),
        ),
        ("optional_name", DbValue::Null),
        ("optional_metadata", DbValue::Null),
        ("created_at", DbValue::Timestamp(created_at)),
        ("owner_id", DbValue::Uuid(owner_id)),
        ("json", DbValue::Json(serde_json::json!({"ok": true}))),
    ]);

    let record = Record::from_store_row(&row).expect("valid neutral row");
    assert_eq!(record.id, 42);
    assert_eq!(record.name, "neutral row");
    assert!(record.enabled);
    assert_eq!(record.score, 4.5);
    assert_eq!(record.payload, vec![1, 2, 3]);
    assert_eq!(
        record.metadata,
        Metadata {
            labels: vec!["rust".into(), "store".into()]
        }
    );
    assert_eq!(record.optional_name, None);
    assert_eq!(record.optional_metadata, None);
    assert_eq!(record.created_at, created_at);
    assert_eq!(record.owner_id, owner_id);
    assert_eq!(record.json, serde_json::json!({"ok": true}));
}

/// Present-but-invalid data must surface as an error; omitted columns are a
/// supported partial-projection case and retain defaults.
#[test]
fn test_from_store_row_reports_invalid_values_and_allows_partial_rows() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct Record {
        id: i32,
        name: String,
    }

    use product_os_store::{DbValue, FromStoreRow, Row};
    let partial =
        Record::from_store_row(&Row::new([("id", DbValue::I64(7))])).expect("partial projection");
    assert_eq!(partial.id, 7);
    assert_eq!(partial.name, "");

    let invalid = Row::new([("id", DbValue::Text("not an integer".into()))]);
    assert!(Record::from_store_row(&invalid).is_err());
}
