//! API stability tests
//!
//! These tests ensure that the public API surface of the macro remains stable
//! and that all expected functionality is present.

use product_os_store::{
    Action, Expression, Fetch, Fields, FromStoreRow, Instruction, ProductOSRelationalObject, Query,
    Row, SortOrder, Target,
};
use product_os_store_macros::{do_not_pluralize, ProductOSRelational};

/// Test that ProductOSRelational derive macro exists and is accessible
#[test]
fn test_derive_macro_exists() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let _ = TestStruct::default();
}

/// Test that do_not_pluralize attribute macro exists
#[test]
fn test_do_not_pluralize_exists() {
    #[derive(ProductOSRelational, Debug, Default)]
    #[do_not_pluralize]
    struct TestStruct {
        id: i32,
    }

    let _ = TestStruct::default();
}

/// Test that all field attributes are recognized
#[test]
fn test_all_field_attributes_exist() {
    // Test primary_key
    #[derive(ProductOSRelational, Debug, Default)]
    struct Test1 {
        #[primary_key]
        id: i32,
    }

    // Test foreign_key
    #[derive(ProductOSRelational, Debug, Default)]
    struct Test2 {
        #[foreign_key]
        parent_id: i32,
    }

    // Test not_null
    #[derive(ProductOSRelational, Debug, Default)]
    struct Test3 {
        #[not_null]
        required: String,
    }

    // Test unique
    #[derive(ProductOSRelational, Debug, Default)]
    struct Test4 {
        #[unique]
        email: String,
    }

    // Note: always_identity and default_identity are tested separately
    // as they have special handling that can cause issues

    let _ = Test1::default();
    let _ = Test2::default();
    let _ = Test3::default();
    let _ = Test4::default();
}

/// Test that ProductOSRelationalObject trait is implemented
#[test]
fn test_trait_implementation() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
        name: String,
    }

    fn requires_trait<T: ProductOSRelationalObject>(_obj: &T) {}

    let obj = TestStruct::default();
    requires_trait(&obj);
}

/// Test relational_test method exists
#[test]
fn test_relational_test_method() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let obj = TestStruct::default();
    obj.relational_test();
}

/// Test relational_query_basic static method exists
#[test]
fn test_relational_query_basic_method() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let condition = Expression::EqualTo("id".to_string(), "1".to_string());

    let query: Query = TestStruct::relational_query_basic(Fields::All, Some(condition));
    let _ = query;
}

/// Test relational_query static method exists
#[test]
fn test_relational_query_method() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let query: Query = TestStruct::relational_query(Fields::All, None, None, None, None);
    let _ = query;
}

/// Test relational_query_advanced static method exists
#[test]
fn test_relational_query_advanced_method() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let query: Query =
        TestStruct::relational_query_advanced(Fields::All, None, None, None, None, None);
    let _ = query;
}

/// Test relational_query_all static method exists
#[test]
fn test_relational_query_all_method() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let query: Query = TestStruct::relational_query_all();
    let _ = query;
}

/// Test driver-neutral row conversion exists.
#[test]
fn test_from_store_row_implementation() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let row = Row::default();
    let _ = TestStruct::from_store_row(&row);
}

/// Test relational_create method exists
#[test]
fn test_relational_create_method() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let obj = TestStruct::default();
    let instruction: Instruction = obj.relational_create(None, None, None);
    let _ = instruction;
}

/// Test relational_alter method exists
#[test]
fn test_relational_alter_method() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let obj = TestStruct::default();
    let instruction: Instruction = obj.relational_alter(None, None);
    let _ = instruction;
}

/// Test relational_drop method exists
#[test]
fn test_relational_drop_method() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let obj = TestStruct::default();
    let instruction: Instruction = obj.relational_drop(None);
    let _ = instruction;
}

/// Test relational_insert method exists
#[test]
fn test_relational_insert_method() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let obj = TestStruct::default();
    let instruction: Instruction = obj.relational_insert();
    let _ = instruction;
}

/// Test relational_update method exists
#[test]
fn test_relational_update_method() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let obj = TestStruct::default();
    let condition = Expression::EqualTo("id".to_string(), "1".to_string());
    let instruction: Instruction = obj.relational_update(condition, None);
    let _ = instruction;
}

/// Test relational_update_custom static method exists
#[test]
fn test_relational_update_custom_method() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let condition = Expression::EqualTo("id".to_string(), "1".to_string());

    let instruction: Instruction =
        TestStruct::relational_update_custom(Fields::All, vec![], condition, None);
    let _ = instruction;
}

/// Test relational_delete static method exists
#[test]
fn test_relational_delete_method() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let condition = Expression::EqualTo("id".to_string(), "1".to_string());

    let instruction: Instruction = TestStruct::relational_delete(condition, None);
    let _ = instruction;
}

/// Test relational_upsert method exists
#[test]
fn test_relational_upsert_method() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let obj = TestStruct::default();
    let instruction: Instruction = obj.relational_upsert(
        Target::Constraint("id".to_string()),
        Action::DoUpdateIfExists,
    );
    let _ = instruction;
}

/// Test that all methods work with complex parameters
#[test]
fn test_methods_with_complex_parameters() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
        name: String,
    }

    let obj = TestStruct::default();

    // Test with full parameters
    let condition1 = Expression::GreaterThan("id".to_string(), "0".to_string());
    let condition2 = Expression::NotEqualTo("name".to_string(), "".to_string());
    let condition = Expression::And(Box::new(condition1), Box::new(condition2));

    let sort_by = vec![
        ("id".to_string(), SortOrder::ASC),
        ("name".to_string(), SortOrder::DESC),
    ];

    let fetch = Fetch::CountWithOffset(10, 0);

    let query = TestStruct::relational_query(
        Fields::All,
        Some(condition.clone()),
        None,
        Some(sort_by),
        Some(fetch),
    );
    let _ = query;

    // Test create with parameters
    let instruction = obj.relational_create(
        Some(Target::Constraint("id".to_string())),
        Some(vec![Action::DoNothingIfExists]),
        None,
    );
    let _ = instruction;
}

/// Test that derive works with generic Default trait
#[test]
fn test_with_default_trait() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct TestStruct {
        id: i32,
    }

    let obj = TestStruct::default();
    let _ = obj.relational_insert();
}

/// Test that derive works with custom Debug implementation
#[test]
fn test_with_debug_trait() {
    #[derive(ProductOSRelational, Default)]
    struct TestStruct {
        id: i32,
    }

    impl std::fmt::Debug for TestStruct {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("TestStruct").field("id", &self.id).finish()
        }
    }

    let obj = TestStruct::default();
    let _ = format!("{:?}", obj);
    let _ = obj.relational_insert();
}

/// Test that multiple structs can derive in same module
#[test]
fn test_multiple_derives_in_module() {
    #[derive(ProductOSRelational, Debug, Default)]
    struct First {
        id: i32,
    }

    #[derive(ProductOSRelational, Debug, Default)]
    struct Second {
        id: i32,
    }

    let first = First::default();
    let second = Second::default();

    let _ = first.relational_insert();
    let _ = second.relational_insert();
}
