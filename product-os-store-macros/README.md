# Product OS : Store Macros

[![Crates.io](https://img.shields.io/crates/v/product-os-store-macros)](https://crates.io/crates/product-os-store-macros)
[![Documentation](https://docs.rs/product-os-store-macros/badge.svg)](https://docs.rs/product-os-store-macros)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-store-macros)

Procedural macros for generating SQL operations from Rust structs.

## Features

- **Type-Safe SQL Generation**: Derive SQL operations from struct definitions
- **Table Naming**: Automatic pluralization or custom table names
- **Constraint Support**: Primary keys, foreign keys, unique constraints, and more
- **Type Mapping**: Convert supported Rust types to SQL types
- **No-std Compatible**: Works in `no_std` environments with `alloc`
- **Zero Runtime Overhead**: All code generation happens at compile time

## Feature Flags

This crate does not define any Cargo feature flags. It is a procedural macro crate -- all code generation happens at compile time.

## Installation

Add Product OS : Store Macros to your `Cargo.toml`:

```toml
[dependencies]
product-os-store-macros = "0.0.12"
product-os-store = { version = "0.0.48", features = ["relational_store"] }

# Required if you use DateTime fields
chrono = "0.4"

# Required if you use Uuid fields
uuid = { version = "1", features = ["serde", "v4"] }

# Required if you use custom types or JSON fields
serde = "1.0"
serde_json = "1.0"
```

Or use cargo:

```bash
cargo add product-os-store-macros@0.0.10
cargo add product-os-store --features relational_store

# Add optional type support as needed
cargo add chrono
cargo add uuid --features serde,v4
cargo add serde
cargo add serde_json
```

### Dependency Notes

The macro itself has minimal dependencies (only `syn`, `quote`, `proc-macro2`, and `Inflector`). However, if your structs use certain types, you'll need to add the corresponding dependencies:

| Type Used | Required Dependency |
|-----------|---------------------|
| `DateTime<Utc>` | `chrono = "0.4"` |
| `Uuid` | `uuid = { version = "1", features = ["serde", "v4"] }` |
| Custom types, `Vec<T>` | `serde = "1.0"`, `serde_json = "1.0"` |
| `serde_json::Value` | `serde_json = "1.0"` |

If you only use primitive types (`i32`, `String`, `bool`, etc.), you don't need these additional dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-store-macros](https://docs.rs/product-os-store-macros).

## Quick Start

```rust
use product_os_store_macros::ProductOSRelational;
use product_os_store::ProductOSRelationalObject;

#[derive(ProductOSRelational, Debug, Default)]
struct User {
    #[primary_key]
    id: i32,
    name: String,
    email: String,
    active: bool,
}

fn main() {
    let user = User {
        id: 1,
        name: "Alice".to_string(),
        email: "alice@example.com".to_string(),
        active: true,
    };

    // Generate INSERT instruction
    let insert = user.relational_insert();

    // Generate SELECT query
    let query = User::relational_query_all();

    // And many more operations...
}
```

## Table Naming

By default, table names are automatically pluralized using English grammar rules:

| Struct Name | Table Name |
|-------------|------------|
| `User` | `Users` |
| `Category` | `Categories` |
| `Person` | `People` |
| `Status` | `Statuses` |

### Disable Pluralization

Use the `#[do_not_pluralize]` attribute to keep the original name:

```rust
#[derive(ProductOSRelational)]
#[do_not_pluralize]
struct Data {
    id: i32,
    value: String,
}
// Table name: "Data" (not "Datas")
```

## Field Attributes

Control SQL constraints and behavior with field attributes:

### `#[primary_key]`
Marks a field as the primary key:

```rust
#[derive(ProductOSRelational)]
struct User {
    #[primary_key]
    id: i32,
    name: String,
}
```

### `#[foreign_key]`
Marks a field as a foreign key reference:

```rust
#[derive(ProductOSRelational)]
struct Post {
    id: i32,
    #[foreign_key]
    user_id: i32,
    content: String,
}
```

### `#[not_null]`
Explicitly adds a NOT NULL constraint (automatic for non-Option types):

```rust
#[derive(ProductOSRelational)]
struct User {
    id: i32,
    #[not_null]
    email: String,  // Explicitly NOT NULL
}
```

### `#[unique]`
Adds a UNIQUE constraint:

```rust
#[derive(ProductOSRelational)]
struct User {
    id: i32,
    #[unique]
    email: String,  // Must be unique
}
```

### `#[always_identity]` / `#[default_identity]`
Marks fields as auto-generated (e.g., SERIAL columns):

```rust
#[derive(ProductOSRelational)]
struct User {
    #[always_identity]
    id: i32,  // Always generated, not included in INSERT
    name: String,
}
```

## Type Mapping

Rust-to-SQL type mappings:

### Primitive Types

| Rust Type | SQL Type | Notes |
|-----------|----------|-------|
| `bool` | `Boolean` | |
| `String`, `&str` | `Text` | Variable length |
| `i8` | `Char` | Single byte |
| `i16`, `u8` | `SmallInt` | 2 bytes |
| `i32`, `u16`, `isize` | `Int` | 4 bytes |
| `i64`, `u32` | `BigInt` | 8 bytes |
| `f32` | `Real` | Single precision |
| `f64` | `Precision` | Double precision |

### Special Types

| Rust Type | SQL Type | Notes |
|-----------|----------|-------|
| `Vec<u8>` | `ByteA` | Binary data |
| `Vec<T>` | `JsonB` | Serialized as JSON |
| `chrono::DateTime<Utc>` | `TimestampTZ` | Timestamp with timezone |
| `uuid::Uuid` | `Uuid` | UUID type |
| `serde_json::Value` | `JsonB` | JSON data |
| Custom types (with Serde) | `JsonB` | Auto-serialized |

### Optional Types

Wrap any type in `Option<T>` to make it nullable:

```rust
#[derive(ProductOSRelational)]
struct User {
    id: i32,                    // NOT NULL (required)
    name: String,               // NOT NULL (required)
    email: Option<String>,      // Nullable
    age: Option<i32>,           // Nullable
    metadata: Option<Value>,    // Nullable JSON
}
```

## Generated Methods

The `ProductOSRelational` derive macro generates a complete implementation of the `ProductOSRelationalObject` trait:

### DDL Operations

Create, alter, and drop tables:

```rust
#[derive(ProductOSRelational)]
struct User { /* ... */ }

let user = User::default();

// CREATE TABLE
let create = user.relational_create(None, None, None);

// ALTER TABLE
let alter = user.relational_alter(None, None);

// DROP TABLE
let drop = user.relational_drop(None);
```

### DML Operations

Insert, update, delete, and upsert records:

```rust
use product_os_store::{Expression, Target, Action};

let user = User { /* ... */ };

// INSERT
let insert = user.relational_insert();

// UPDATE with condition
let condition = Expression::EqualTo("id".to_string(), "1".to_string());
let update = user.relational_update(condition.clone(), None);

// DELETE (static method)
let delete = User::relational_delete(condition.clone(), None);

// UPSERT
let upsert = user.relational_upsert(
    Target::Constraint("id".to_string()),
    Action::DoUpdateIfExists
);
```

### Query Operations

Build SELECT queries with various options:

```rust
use product_os_store::{Fields, Expression, SortOrder, Fetch};

// SELECT *
let query_all = User::relational_query_all();

// SELECT with condition
let condition = Expression::EqualTo("active".to_string(), "true".to_string());
let query = User::relational_query_basic(Fields::All, Some(condition));

// SELECT with sorting and pagination
let query = User::relational_query(
    Fields::All,
    Some(condition),
    None,  // group_by
    Some(vec![("name".to_string(), SortOrder::ASC)]),
    Some(Fetch::CountWithOffset(10, 0))
);

// SELECT with joins (advanced)
let query = User::relational_query_advanced(
    Fields::All,
    Some(join),  // Join configuration
    Some(condition),
    None,  // group_by
    None,  // sort_by
    None   // fetch
);
```

### Utility Methods

```rust
use product_os_store::{FromStoreRow, Row};

// Populate from a driver-neutral database row.
let row = Row::default();
let user = User::from_store_row(&row)?;

// Debug field information
user.relational_test();
```

## Examples

### Basic CRUD Operations

```rust
use product_os_store_macros::ProductOSRelational;
use product_os_store::{ProductOSRelationalObject, Expression};

#[derive(ProductOSRelational, Debug, Default)]
struct Product {
    #[primary_key]
    id: i32,
    name: String,
    price: f64,
    in_stock: bool,
}

fn main() {
    let product = Product {
        id: 1,
        name: "Widget".to_string(),
        price: 29.99,
        in_stock: true,
    };

    // Create table
    let create_table = product.relational_create(None, None, None);

    // Insert product
    let insert = product.relational_insert();

    // Query all products
    let query = Product::relational_query_all();

    // Update price
    let condition = Expression::EqualTo("id".to_string(), "1".to_string());
    let update = product.relational_update(condition, None);
}
```

### Working with Relations

```rust
#[derive(ProductOSRelational, Debug, Default)]
struct Author {
    #[primary_key]
    id: i32,
    #[unique]
    email: String,
    name: String,
}

#[derive(ProductOSRelational, Debug, Default)]
struct Book {
    #[primary_key]
    id: i32,
    title: String,
    #[foreign_key]
    author_id: i32,
    published_year: Option<i32>,
}
```

### Complex Types

```rust
use serde::{Serialize, Deserialize};
use chrono::{DateTime, Utc};
use uuid::Uuid;

#[derive(Debug, Serialize, Deserialize)]
struct Metadata {
    tags: Vec<String>,
    views: i32,
}

#[derive(ProductOSRelational, Debug)]
struct Article {
    #[primary_key]
    id: Uuid,
    title: String,
    content: String,
    metadata: Metadata,  // Stored as JSON
    created_at: DateTime<Utc>,
    updated_at: Option<DateTime<Utc>>,
}
```

## Best Practices

### 1. Use Appropriate Types

Choose types that match your database schema:

```rust
// ✅ Good: Explicit types
#[derive(ProductOSRelational)]
struct User {
    id: i32,              // Standard integer ID
    age: Option<u8>,      // Optional small int
    balance: f64,         // Decimal
}

// ❌ Avoid: Overly large types when not needed
#[derive(ProductOSRelational)]
struct User {
    age: i64,  // Overkill for age (use u8 or i16)
}
```

### 2. Use Option for Nullable Fields

Make nullability explicit:

```rust
#[derive(ProductOSRelational)]
struct User {
    id: i32,                    // Required
    email: String,              // Required
    phone: Option<String>,      // Optional - nullable in database
    bio: Option<String>,        // Optional - nullable in database
}
```

### 3. Use field attributes

Use attributes to enforce database constraints:

```rust
#[derive(ProductOSRelational)]
struct User {
    #[primary_key]
    id: i32,

    #[unique]
    #[not_null]
    email: String,

    #[foreign_key]
    organization_id: i32,
}
```

### 4. Custom Types with Serde

Store complex data as JSON:

```rust
use serde::{Serialize, Deserialize};

#[derive(Debug, Serialize, Deserialize, Clone)]
struct Address {
    street: String,
    city: String,
    country: String,
}

#[derive(ProductOSRelational)]
struct User {
    id: i32,
    name: String,
    address: Address,  // Automatically stored as JSONB
}
```

## Compatibility

- **Rust**: Requires 1.69 or later
- **no_std**: Compatible (requires `alloc`)
- **Databases**: Designed for use with PostgreSQL and SQLite via `product-os-store`

## Limitations

### Current Limitations

1. **DateTime/Uuid**: Some generated code may have issues with type references (being addressed)
2. **Identity Columns**: `always_identity` and `default_identity` may generate invalid code in some cases
3. **i8 Type**: Maps to `Char` but may need parameter adjustment

These limitations are documented and will be addressed in future versions. Most are edge cases that don't affect typical usage.

## Troubleshooting

### Compilation Errors

**Problem**: "cannot find type `Row` in this scope"

**Solution**: Make sure you have the correct imports:

```rust
use product_os_store::{FromStoreRow, ProductOSRelationalObject, Row};
```

**Problem**: "attribute `primary_key` is currently unknown"

**Solution**: The attribute is recognized by the derive macro. Ensure you're using `#[derive(ProductOSRelational)]`.

### Runtime Issues

**Problem**: Table names not pluralizing correctly

**Solution**: Use `#[do_not_pluralize]` for explicit control:

```rust
#[derive(ProductOSRelational)]
#[do_not_pluralize]
struct Data { /* ... */ }
```

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
