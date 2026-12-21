# Product OS Store

[![Crates.io](https://img.shields.io/crates/v/product-os-store)](https://crates.io/crates/product-os-store)
[![Documentation](https://docs.rs/product-os-store/badge.svg)](https://docs.rs/product-os-store)
[![Rust 1.94+](https://img.shields.io/badge/rust-1.94%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-store)

Interfaces and backends for key-value, queue, and relational storage.

## Feature flags

Enable the features for the storage backends your application uses.

#### Key-Value Store
- `key_value_store`. Core key-value API
- `redis_key_value_store`, `memory_key_value_store`, `file_key_value_store`

#### Queue Store
- `queue_store`. Core queue API
- `redis_queue_store`, `memory_queue_store`, `file_queue_store`

#### Memory-Mapped Store
- `memory_mapped_store`. Binary keys, range scans, batch writes
- `memory_memory_mapped_store`, `lmdb_memory_mapped_store`

#### Relational Store
- `relational_store`. Core relational API
- `rusqlite_relational_store`. Embedded synchronous SQLite implementation
- `sqlx_postgres_relational_store`, `sqlx_sqlite_relational_store`. SQLx-backed implementations
- `sqlx-extension`. Explicitly expose SQLx compatibility types

#### Vector Store
- `vector_store`. Dense ANN index trait
- LanceDB support was removed because its dependency graph selects Ring. Use the memory/sink backend or PostgreSQL pgvector.
- `pgvector_vector_store`. PostgreSQL pgvector backend
- `sink_vector_store`. No-op vector backend

#### Keyword Store
- `keyword_store`. Full-text / BM25 index trait
- `tantivy_keyword_store`. Tantivy backend
- `sink_keyword_store`. No-op keyword backend

#### Placeholders (not yet implemented)
- `document_store`, `event_store`

**`default` features:** `product-os-configuration/std`

## Features

### Key-Value Stores
- **Redis**: Key-value storage with TLS support
- **In-Memory**: Ephemeral storage
- **File-Based**: Persistent file-backed storage using `redb`
- **Sink**: No-op implementation

### Queue Stores
- **Redis Queues**: Distributed queue implementation
- **In-Memory Queues**: Ephemeral queues
- **File-Based Queues**: Persistent queues

### Relational Stores
- **PostgreSQL**: Full-featured PostgreSQL support with async operations
- **SQLite**: Embedded database support
- **Query Builder**: Type-safe SQL query construction
- **SQL Injection Protection**: Built-in validation and sanitization

## Installation

Add to your `Cargo.toml`:

```toml
[dependencies]
product-os-store = { version = "0.0.49", features = ["redis_key_value_store", "sqlx_postgres_relational_store"] }
product-os-configuration = "0.0.49"
```

Full API documentation is available at [docs.rs/product-os-store](https://docs.rs/product-os-store).

## Usage examples

### Key-Value Store

```rust
use product_os_store::{ProductOSKeyValueStore, ProductOSStoreError};
use product_os_store::{KeyValueStore, KeyValueKind};

fn main() -> Result<(), ProductOSStoreError> {
    // Configure a Redis key-value store
    let config = KeyValueStore {
        enabled: true,
        kind: KeyValueKind::Redis,
        host: "localhost".to_string(),
        port: 6379,
        secure: false,
        db_number: 0,
        db_name: None,
        username: None,
        password: Some("mypassword".to_string()),
        pool_size: 5,
        default_limit: 100,
        default_offset: 0,
        prefix: None,
    };

    let mut store = ProductOSKeyValueStore::try_new(&config)?;
    store.connect()?;

    // Set a group (namespace) for operations
    store.set_group("users");

    // Store and retrieve values
    store.group_set("user:1", r#"{"name":"John","email":"john@example.com"}"#)?;
    let user_data = store.group_get("user:1")?;

    // Find keys with a pattern
    let all_users = store.group_find(Some("user:*"))?;

    // Clean up
    store.group_remove("user:1")?;
    store.disconnect()?;

    Ok(())
}
```

### Queue Store

```rust
use product_os_store::{ProductOSQueueStore, ProductOSStoreError};
use product_os_store::{QueueStore, QueueKind};

fn main() -> Result<(), ProductOSStoreError> {
    let config = QueueStore {
        enabled: true,
        kind: QueueKind::Redis,
        host: "localhost".to_string(),
        port: 6379,
        secure: false,
        db_number: 0,
        db_name: None,
        username: None,
        password: None,
        pool_size: 5,
        default_limit: 100,
        default_offset: 0,
        prefix: None,
    };

    let mut store = ProductOSQueueStore::try_new(&config)?;
    store.connect()?;
    store.set_queue("tasks");

    // Push items to the queue
    store.queue_push(r#"{"task":"process_order","id":123}"#)?;
    store.queue_push(r#"{"task":"send_email","id":456}"#)?;

    // Pop items from the queue
    let task = store.queue_pop()?;
    println!("Processing: {}", task);

    store.disconnect()?;
    Ok(())
}
```

### Exact decimals and bound statements

`DbValue::Decimal` carries a `BigDecimal` without converting through floating
point. PostgreSQL binds and reads it as `NUMERIC`. The unified store exposes
`query_statement`, `execute_statement`, and `transaction_statements` for
bound SQL without requiring SQLx access.

```rust
use product_os_store::{BigDecimal, DbValue, ProductOSRelationalStore, Statement};

async fn read_amount(store: &ProductOSRelationalStore)
    -> Result<BigDecimal, product_os_store::ProductOSStoreError>
{
    let amount: BigDecimal = "12345678901234567890.123456789".parse().unwrap();
    let rows = store.query_statement(&Statement::new(
        "SELECT $1::numeric AS amount", // PostgreSQL placeholder
        [DbValue::Decimal(amount)],
    )).await?;
    rows[0].get("amount")
}
```
SQLite binds decimals as text. Use a TEXT column for exact storage because SQLite's
NUMERIC affinity can convert values to floating point. Text comparisons and arithmetic
follow SQLite's text and numeric conversion rules. Use `?1` placeholders for SQLite.

The derive macro maps `BigDecimal` and `Option<BigDecimal>` to unconstrained NUMERIC on
PostgreSQL and TEXT on SQLite. The existing `Value::Decimal(f32)` and
`Value::BigDecimal(f64)` remain floating-point variants.

### Relational Store with Query Builder

```rust
use product_os_store::{
    ProductOSRelationalStore, Query, Fields, Field, Table,
    Expression, Instruction, Value, InstructionType
};
use product_os_store::{RelationalStore, RelationalKind};

#[tokio::main]
async fn main() -> Result<(), product_os_store::ProductOSStoreError> {
    // Configure PostgreSQL connection
    let config = RelationalStore {
        enabled: true,
        kind: RelationalKind::Postgres,
        host: "localhost".to_string(),
        port: 5432,
        secure: false,
        db_name: "mydb".to_string(),
        username: Some("postgres".to_string()),
        password: Some("password".to_string()),
        pool_size: 5,
        default_limit: 100,
        default_offset: 0,
        prefix: None,
    };

    let mut store = ProductOSRelationalStore::try_new(&config)?;
    store.connect().await?;

    // Build a query using the type-safe query builder
    let query = Query::QueryComplete(
        Table::Table("users".to_string()),
        None, // join
        Some(Fields::Specific(vec![
            Field::Name("id".to_string()),
            Field::Name("name".to_string()),
            Field::Name("email".to_string()),
        ])),
        None, // distinct
        Some(Expression::And(
            Box::new(Expression::EqualTo("status".to_string(), "'active'".to_string())),
            Box::new(Expression::GreaterThan("age".to_string(), "18".to_string())),
        )),
        None, // group_by
        None, // having
        Some(vec![("created_at".to_string(), product_os_store::SortOrder::DESC)]),
        Some(product_os_store::Fetch::Count(10)),
        None, // into
    );

    // Execute query
    let rows = store.get_all_specific(&query).await?;

    // Insert data
    let insert = Instruction::Insert(
        "users".to_string(),
        Fields::SpecificString(vec!["name".to_string(), "email".to_string()]),
        vec![
            Value::String("Jane Doe".to_string()),
            Value::String("jane@example.com".to_string()),
        ],
        None,
    );

    store.insert(&insert).await?;

    store.disconnect().await?;
    Ok(())
}
```

### Type-Safe Row Handling

```rust
use product_os_store::{ProductOSRelationalObject, Query, Fields, Table};
use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Serialize, Deserialize)]
struct User {
    id: i32,
    name: String,
    email: String,
}

impl ProductOSRelationalObject for User {
    fn relational_test(&self) {
        println!("User: {} <{}>", self.name, self.email);
    }

    // `FromStoreRow` maps a driver-neutral `product_os_store::Row` into User.

    // ... implement other required methods
}

#[tokio::main]
async fn main() -> Result<(), product_os_store::ProductOSStoreError> {
    let mut store = /* ... configure store ... */;
    let query = /* ... build query ... */;

    // Get typed results
    let users: Vec<User> = store.get_all(&query).await?;
    for user in users {
        user.relational_test();
    }

    Ok(())
}
```

## Best practices

### Connection Management

Always call `connect()` before operations and `disconnect()` when done:

```rust
let mut store = ProductOSKeyValueStore::try_new(&config)?;
store.connect()?;
// ... perform operations ...
store.disconnect()?;
```

### Error handling

All I/O operations return `Result<T, ProductOSStoreError>`. Handle errors appropriately:

```rust
match store.group_get("key") {
    Ok(value) => println!("Value: {}", value),
    Err(ProductOSStoreError::ReadError(e)) => eprintln!("Read failed: {}", e),
    Err(ProductOSStoreError::ConnectionError(e)) => eprintln!("Connection issue: {}", e),
    Err(e) => eprintln!("Other error: {:?}", e),
}
```

### SQL Injection Protection

The query builder automatically validates and sanitizes inputs. For raw queries, always use parameterized queries or validation:

```rust
// Safe: Using query builder
let query = Query::QueryComplete(
    Table::Table("users".to_string()),
    None,
    Some(Fields::All),
    None,
    Some(Expression::EqualTo("email".to_string(), "'user@example.com'".to_string())),
    None, None, None, None, None,
);

// For raw queries, ensure proper escaping
store.get_raw("SELECT * FROM users WHERE id = $1").await?;
```

### Feature Optimization

Only enable the features you need to minimize dependencies and compile time:

```toml
# Minimal installation with only PostgreSQL
[dependencies]
product-os-store = { version = "0.0.49", default-features = false, features = ["sqlx_postgres_relational_store"] }
```

```toml
# Full installation with all backends
[dependencies]
product-os-store = { version = "0.0.49", features = [
    "redis_key_value_store",
    "redis_queue_store",
    "sqlx_postgres_relational_store",
    "sqlx_sqlite_relational_store"
] }
```

## Performance considerations

- **Connection Pooling**: Relational stores use connection pooling internally
- **Async Operations**: Relational stores are fully async for better performance
- **Memory Efficiency**: String operations use efficient formatting and minimize allocations
- **Feature Flags**: Only compile what you need

## Security

PostgreSQL TCP connections require certificate-chain and hostname verification.
Store forces SQLx `verify-full` for TCP connections. An explicit connection URL
with `sslmode=disable` is accepted only for a literal loopback address when
`secure` is false. Unix socket URLs are rejected by this connection path.

SQLx constructs its own AWS-LC TLS provider. The Product OS restricted provider
does not constrain SQLx algorithms, so this connection path cannot enforce
quantum-only TLS.

- SQL injection protection through input validation
- TLS support for Redis connections
- Secure password handling (passwords not logged)
- Input sanitization in query builder

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Structured storage diagnostics

Hook-aware wrappers report the backend, operation, outcome, duration, reason,
explanation and stage. Successful calls use Debug. Expected rejections use
Warn, and infrastructure failures use Error. Validate custom policies against
`events::ALL`.

`ProductOSStoreError` includes `BackendError` and `TransactionError`.
Transaction errors retain the primary cause and rollback outcome. A rollback
failure does not replace the primary error. Driver messages remain available
to callers and are excluded from events.

Redb events distinguish missing tables or values, locks, corruption, format
mismatches, oversized values and I/O failures. Redis events distinguish
authentication, permission, timeout, connection, topology and transaction
errors. Empty queue reads use `operation.empty` at Debug.

Relational wrappers report interrupted futures and unwinding panics.
Interruption does not establish rollback or retry safety. Row decoding is
reported separately from the backend read. The deprecated sequential batch
API does not wrap its operations in a transaction.
