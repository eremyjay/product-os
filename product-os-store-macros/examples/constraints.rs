//! Constraints example demonstrating various field attributes.
//!
//! This example shows:
//! - Primary key constraints
//! - Foreign key relationships
//! - Unique constraints
//! - NOT NULL constraints (implicit and explicit)
//!
//! Note: To run this example, you need product-os-store in your dependencies:
//! ```toml
//! [dependencies]
//! product-os-store = { version = "0.0.32", features = ["relational_store"] }
//! ```

use product_os_store::ProductOSRelationalObject;
use product_os_store_macros::ProductOSRelational;

/// Organization table - parent entity
#[derive(ProductOSRelational, Debug, Default, Clone)]
struct Organization {
    #[primary_key]
    id: i32,

    /// Organization name must be unique
    #[unique]
    name: String,

    /// Optional description
    description: Option<String>,
}

/// User table - with foreign key to Organization
#[derive(ProductOSRelational, Debug, Default, Clone)]
struct User {
    /// Primary key
    #[primary_key]
    id: i32,

    /// Email must be unique and not null
    #[unique]
    #[not_null]
    email: String,

    /// Username must be unique
    #[unique]
    username: String,

    /// Foreign key reference to Organization
    #[foreign_key]
    organization_id: i32,

    /// User's full name (required - non-Option implies NOT NULL)
    full_name: String,

    /// Optional phone number
    phone: Option<String>,

    /// Account status
    is_active: bool,
}

/// Post table - with foreign key to User
#[derive(ProductOSRelational, Debug, Default, Clone)]
struct Post {
    #[primary_key]
    id: i32,

    /// Foreign key to User
    #[foreign_key]
    author_id: i32,

    /// Post title (required)
    title: String,

    /// Post content (required)
    content: String,

    /// Optional URL-friendly slug (must be unique if present)
    #[unique]
    slug: Option<String>,

    /// Whether the post is published
    published: bool,
}

fn main() {
    println!("=== Constraints Example ===\n");

    // Create sample data
    let org = Organization {
        id: 1,
        name: "Example Corp".to_string(),
        description: Some("An example organization".to_string()),
    };

    let user = User {
        id: 1,
        email: "alice@example.com".to_string(),
        username: "alice".to_string(),
        organization_id: org.id,
        full_name: "Alice Johnson".to_string(),
        phone: Some("+1-555-0123".to_string()),
        is_active: true,
    };

    let post = Post {
        id: 1,
        author_id: user.id,
        title: "My First Post".to_string(),
        content: "This is the content of my first post.".to_string(),
        slug: Some("my-first-post".to_string()),
        published: true,
    };

    println!("Constraint Types Demonstrated:\n");

    println!("1. PRIMARY KEY:");
    println!("   - Organization.id");
    println!("   - User.id");
    println!("   - Post.id");
    println!();

    println!("2. FOREIGN KEY (relationships):");
    println!("   - User.organization_id → Organization.id");
    println!("   - Post.author_id → User.id");
    println!();

    println!("3. UNIQUE:");
    println!("   - Organization.name");
    println!("   - User.email");
    println!("   - User.username");
    println!("   - Post.slug (when present)");
    println!();

    println!("4. NOT NULL:");
    println!("   - All non-Option fields are implicitly NOT NULL");
    println!("   - User.email (explicitly marked)");
    println!("   - User.full_name (implicit from non-Option)");
    println!();

    println!("5. NULLABLE:");
    println!("   - Organization.description (Option<String>)");
    println!("   - User.phone (Option<String>)");
    println!("   - Post.slug (Option<String>)");
    println!();

    // Generate CREATE TABLE statements
    println!("Creating tables with constraints:");
    let _ = org.relational_create(None, None, None);
    println!("  ✓ Organizations table with UNIQUE(name)");

    let _ = user.relational_create(None, None, None);
    println!("  ✓ Users table with:");
    println!("      - UNIQUE(email, username)");
    println!("      - FOREIGN KEY(organization_id)");

    let _ = post.relational_create(None, None, None);
    println!("  ✓ Posts table with:");
    println!("      - UNIQUE(slug)");
    println!("      - FOREIGN KEY(author_id)");

    println!("\n=== Example Complete ===");
    println!("\nBest Practices:");
    println!("  • Use #[primary_key] for unique identifiers");
    println!("  • Use #[foreign_key] for relationships");
    println!("  • Use #[unique] to enforce uniqueness");
    println!("  • Use Option<T> for nullable fields");
    println!("  • Non-Option fields are automatically NOT NULL");
}
