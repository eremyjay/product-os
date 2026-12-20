//! Test helpers and fixtures for product-os-store-macros tests
//!
//! This module provides common test utilities, sample structs, and helper functions
//! used across multiple test files.

#![allow(dead_code)]

use chrono::{DateTime, Utc};
use serde_json::Value;
use uuid::Uuid;

/// Basic struct with common field types for testing
#[derive(Debug, Default)]
pub struct BasicTestStruct {
    pub id: i32,
    pub name: String,
    pub active: bool,
}

/// Struct with Option types for nullable field testing
#[derive(Debug, Default)]
pub struct OptionalFieldsStruct {
    pub id: i32,
    pub name: Option<String>,
    pub count: Option<i32>,
    pub active: Option<bool>,
}

/// Struct with all numeric types
#[derive(Debug, Default)]
pub struct NumericTypesStruct {
    pub id: i32,
    pub byte_val: u8,
    pub small_int: i16,
    pub int_val: i32,
    pub big_int: i64,
    pub unsigned_small: u16,
    pub unsigned_int: u32,
    pub float_val: f32,
    pub double_val: f64,
}

/// Struct with DateTime and Uuid types
#[derive(Debug)]
pub struct SpecialTypesStruct {
    pub id: i32,
    pub created_at: DateTime<Utc>,
    pub updated_at: Option<DateTime<Utc>>,
    pub uuid: Uuid,
    pub optional_uuid: Option<Uuid>,
}

impl Default for SpecialTypesStruct {
    fn default() -> Self {
        Self {
            id: 0,
            created_at: Utc::now(),
            updated_at: None,
            uuid: Uuid::default(),
            optional_uuid: None,
        }
    }
}

/// Struct with JSON and Vec types
#[derive(Debug, Default)]
pub struct ComplexTypesStruct {
    pub id: i32,
    pub data: Value,
    pub optional_data: Option<Value>,
    pub bytes: Vec<u8>,
    pub optional_bytes: Option<Vec<u8>>,
}

/// Struct with custom Vec types (will be stored as JSON)
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct VecTypesStruct {
    pub id: i32,
    pub tags: Vec<String>,
    pub numbers: Vec<i32>,
    pub optional_tags: Option<Vec<String>>,
}

/// Struct to test field skipping (_id, _identity)
#[derive(Debug, Default)]
pub struct SkipFieldsStruct {
    pub _id: i32,
    pub _identity: String,
    pub name: String,
    pub active: bool,
}

/// Helper function to verify a type implements ProductOSRelationalObject trait
/// This is a compile-time check
#[allow(dead_code)]
pub fn verify_relational_object<T>(_obj: &T)
where
    T: product_os_store::ProductOSRelationalObject,
{
    // If this compiles, the trait is implemented
}

/// Helper to create a test DateTime
pub fn test_datetime() -> DateTime<Utc> {
    use chrono::TimeZone;
    Utc.with_ymd_and_hms(2024, 1, 1, 12, 0, 0).unwrap()
}

/// Helper to create a test Uuid
pub fn test_uuid() -> Uuid {
    Uuid::parse_str("550e8400-e29b-41d4-a716-446655440000").unwrap()
}

/// Helper to create test JSON value
pub fn test_json() -> Value {
    serde_json::json!({
        "key": "value",
        "number": 42,
        "nested": {
            "inner": "data"
        }
    })
}
