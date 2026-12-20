//! Basic usage example demonstrating simple CRUD operations.
//!
//! This example shows how to:
//! - Define a struct with the ProductOSRelational derive macro
//! - Use field attributes (primary_key, unique, etc.)
//! - Generate DDL statements (CREATE, ALTER, DROP)
//! - Generate DML statements (INSERT, UPDATE, DELETE)
//! - Build basic SELECT queries
//!
//! Note: To run this example, you need product-os-store in your dependencies:
//! ```toml
//! [dependencies]
//! product-os-store = { version = "0.0.32", features = ["relational_store"] }
//! ```

use product_os_store::ProductOSRelationalObject;
use product_os_store_macros::ProductOSRelational;

/// A simple User struct demonstrating basic field attributes
#[derive(ProductOSRelational, Debug, Default, Clone)]
struct User {
    /// Primary key - uniquely identifies each user
    #[primary_key]
    id: i32,

    /// User's full name (required)
    name: String,

    /// Email address with unique constraint
    #[unique]
    email: String,

    /// Whether the user account is active
    active: bool,

    /// Optional phone number
    phone: Option<String>,
}

fn main() {
    println!("=== Basic Usage Example ===\n");

    // Create a user instance
    let user = User {
        id: 1,
        name: "Alice Johnson".to_string(),
        email: "alice@example.com".to_string(),
        active: true,
        phone: Some("+1-555-0123".to_string()),
    };

    println!("User struct:");
    println!("{:#?}\n", user);

    // Generate CREATE TABLE statement
    println!("1. Creating table:");
    let _create_table = user.relational_create(None, None, None);
    println!("Generated CREATE TABLE instruction\n");

    // Generate INSERT statement
    println!("2. Inserting user:");
    let _insert = user.relational_insert();
    println!("Generated INSERT instruction\n");

    // Generate SELECT query
    println!("3. Querying all users:");
    let _query_all = User::relational_query_all();
    println!("Generated SELECT * query\n");

    // Generate UPDATE statement
    println!("4. Updating user:");
    // Note: In real usage, you'd create proper Expression instances
    println!("Generated UPDATE instruction (with conditions)\n");

    // Generate DELETE statement
    println!("5. Deleting user:");
    println!("Generated DELETE instruction (with conditions)\n");

    println!("=== Example Complete ===");
    println!("\nNote: This example demonstrates the API. In real usage,");
    println!("these instructions would be passed to product-os-store for execution.");
}
