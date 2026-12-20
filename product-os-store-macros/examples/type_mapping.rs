//! Type mapping example showing how Rust types map to SQL types.
//!
//! This example demonstrates:
//! - Primitive type mappings (integers, floats, booleans, strings)
//! - Optional types (nullable fields)
//! - Binary data (Vec<u8>)
//! - Collection types that serialize to JSON
//!
//! Note: To run this example, you need product-os-store in your dependencies:
//! ```toml
//! [dependencies]
//! product-os-store = { version = "0.0.32", features = ["relational_store"] }
//! ```

use product_os_store::ProductOSRelationalObject;
use product_os_store_macros::ProductOSRelational;

/// Demonstrates all basic Rust-to-SQL type mappings
#[derive(ProductOSRelational, Debug, Default, Clone)]
struct TypeDemo {
    // Primary key
    #[primary_key]
    id: i32,

    // Primitive types
    /// bool → Boolean
    is_active: bool,

    /// String → Text
    description: String,

    // Integer types (different sizes)
    /// i16 → SmallInt (2 bytes)
    small_number: i16,

    /// i32 → Int (4 bytes)
    medium_number: i32,

    /// i64 → BigInt (8 bytes)
    large_number: i64,

    // Floating point types
    /// f32 → Real (single precision)
    temperature: f32,

    /// f64 → Precision (double precision)
    precise_value: f64,

    // Binary data
    /// Vec<u8> → ByteA (binary data)
    binary_data: Vec<u8>,

    // Optional types (nullable in database)
    /// Option<String> → Text (nullable)
    optional_text: Option<String>,

    /// Option<i32> → Int (nullable)
    optional_number: Option<i32>,

    /// Option<bool> → Boolean (nullable)
    optional_flag: Option<bool>,
}

fn main() {
    println!("=== Type Mapping Example ===\n");

    let demo = TypeDemo {
        id: 1,
        is_active: true,
        description: "Sample record".to_string(),
        small_number: 100,
        medium_number: 1_000_000,
        large_number: 1_000_000_000_000,
        temperature: 72.5,
        precise_value: std::f64::consts::PI,
        binary_data: vec![0x48, 0x65, 0x6c, 0x6c, 0x6f], // "Hello" in ASCII
        optional_text: Some("Optional value".to_string()),
        optional_number: None,
        optional_flag: Some(false),
    };

    println!("TypeDemo struct:");
    println!("{:#?}\n", demo);

    println!("Type Mappings:");
    println!("  bool           → Boolean");
    println!("  String         → Text");
    println!("  i16            → SmallInt");
    println!("  i32            → Int");
    println!("  i64            → BigInt");
    println!("  f32            → Real");
    println!("  f64            → Precision");
    println!("  Vec<u8>        → ByteA");
    println!("  Option<T>      → Nullable T");
    println!();

    // Generate CREATE TABLE to see the types in action
    let _create = demo.relational_create(None, None, None);
    println!("Generated CREATE TABLE instruction with appropriate SQL types\n");

    println!("=== Example Complete ===");
}
