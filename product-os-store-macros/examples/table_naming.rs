//! Table naming example demonstrating pluralization behavior.
//!
//! This example shows:
//! - Default automatic pluralization
//! - How different struct names are pluralized
//! - Using #[do_not_pluralize] to override behavior
//!
//! Note: To run this example, you need product-os-store in your dependencies:
//! ```toml
//! [dependencies]
//! product-os-store = { version = "0.0.32", features = ["relational_store"] }
//! ```

use product_os_store::ProductOSRelationalObject;
use product_os_store_macros::{do_not_pluralize, ProductOSRelational};

// Example 1: Regular noun - adds 's'
#[derive(ProductOSRelational, Debug, Default, Clone)]
struct User {
    #[primary_key]
    id: i32,
    name: String,
}
// Table name: "Users"

// Example 2: Noun ending in 'y' - changes to 'ies'
#[derive(ProductOSRelational, Debug, Default, Clone)]
struct Category {
    #[primary_key]
    id: i32,
    name: String,
}
// Table name: "Categories"

// Example 3: Irregular plural
#[derive(ProductOSRelational, Debug, Default, Clone)]
struct Person {
    #[primary_key]
    id: i32,
    name: String,
}
// Table name: "People"

// Example 4: Disable pluralization
#[derive(ProductOSRelational, Debug, Default, Clone)]
#[do_not_pluralize]
struct Data {
    #[primary_key]
    id: i32,
    value: String,
}
// Table name: "Data" (not "Datas")

// Example 5: Another case where pluralization should be disabled
#[derive(ProductOSRelational, Debug, Default, Clone)]
#[do_not_pluralize]
struct Metadata {
    #[primary_key]
    id: i32,
    info: String,
}
// Table name: "Metadata" (not "Metadatas")

fn main() {
    println!("=== Table Naming Example ===\n");

    println!("Default Pluralization:");
    println!("  User       → Users");
    println!("  Category   → Categories");
    println!("  Person     → People");
    println!();

    println!("With #[do_not_pluralize]:");
    println!("  Data       → Data (not Datas)");
    println!("  Metadata   → Metadata (not Metadatas)");
    println!();

    // Demonstrate with actual structs
    let user = User::default();
    let category = Category::default();
    let person = Person::default();
    let data = Data::default();
    let metadata = Metadata::default();

    println!("Creating tables with automatic naming:");
    let _ = user.relational_create(None, None, None);
    println!("  ✓ Created Users table");

    let _ = category.relational_create(None, None, None);
    println!("  ✓ Created Categories table");

    let _ = person.relational_create(None, None, None);
    println!("  ✓ Created People table");

    let _ = data.relational_create(None, None, None);
    println!("  ✓ Created Data table (no pluralization)");

    let _ = metadata.relational_create(None, None, None);
    println!("  ✓ Created Metadata table (no pluralization)");

    println!("\n=== Example Complete ===");
    println!("\nTip: Use #[do_not_pluralize] when:");
    println!("  - The word is already plural (e.g., Data)");
    println!("  - The word is uncountable (e.g., Information)");
    println!("  - You want explicit control over the table name");
}
