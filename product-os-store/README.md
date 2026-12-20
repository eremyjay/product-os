# Product OS : Store

[![Crates.io](https://img.shields.io/crates/v/product-os-store)](https://crates.io/crates/product-os-store)
[![Documentation](https://docs.rs/product-os-store/badge.svg)](https://docs.rs/product-os-store)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-store)

Interfaces and backends for key-value, queue, and relational storage.

## Feature Flags

Choose only the features you need to minimize dependencies:

#### Key-Value Store
- `key_value_store` — core key-value API
- `redis_key_value_store`, `memory_key_value_store`, `file_key_value_store`

#### Queue Store
- `queue_store` — core queue API
- `redis_queue_store`, `memory_queue_store`, `file_queue_store`

#### Memory-Mapped Store
- `memory_mapped_store` — binary keys, range scans, batch writes
- `memory_memory_mapped_store`, `lmdb_memory_mapped_store`

#### Relational Store
- `relational_store` — core relational API
- `rusqlite_relational_store` — embedded synchronous SQLite implementation
- `sqlx_postgres_relational_store`, `sqlx_sqlite_relational_store` — SQLx-backed implementations
- `sqlx-extension` — explicitly expose SQLx compatibility types

#### Vector Store
- `vector_store` — dense ANN index trait
- LanceDB support was removed because its dependency graph selects Ring. Use the memory/sink backend or PostgreSQL pgvector.
- `pgvector_vector_store` — PostgreSQL pgvector backend
- `sink_vector_store` — no-op vector backend

#### Keyword Store
- `keyword_store` — full-text / BM25 index trait
- `tantivy_keyword_store` — Tantivy backend
- `sink_keyword_store` — no-op keyword backend

#### Placeholders (not yet implemented)
- `document_store`, `event_store`

**`default` features:** `product-os-configuration/std`


## Features

### Key-Value Stores
- **Redis**: Key-value storage with TLS support
- **In-Memory**: Ephemeral storage for development and testing
- **File-Based**: Persistent file-backed storage using `redb`
- **Sink**: No-op implementation for testing and mocking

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
product-os-store = { version = "0.0.47", features = ["redis_key_value_store", "sqlx_postgres_relational_store"] }
product-os-configuration = "0.0.48"
```

Full API documentation is available at [docs.rs/product-os-store](https://docs.rs/product-os-store).

## Usage Examples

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

SQLite binds decimals as text. Use a TEXT column for exact storage because
SQLite's NUMERIC affinity can convert values to floating point. Text comparisons
and arithmetic follow SQLite's text and numeric conversion rules. Use `?1`
placeholders for SQLite. The derive macro maps `BigDecimal` and
`Option<BigDecimal>` to unconstrained NUMERIC on PostgreSQL and TEXT on SQLite.
The existing `Value::Decimal(f32)` and `Value::BigDecimal(f64)` remain
floating-point variants.

The PostgreSQL decimal integration test also measures bulk inserts with native
bindings and text-to-numeric casts. Set `PRODUCT_OS_TEST_POSTGRES_URL` to a
disposable database and run `cargo test --release --features postgres_relational_store --test decimal_postgres_tests -- --nocapture`.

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

## Best Practices

### Connection Management

Always call `connect()` before operations and `disconnect()` when done:

```rust
let mut store = ProductOSKeyValueStore::try_new(&config)?;
store.connect()?;
// ... perform operations ...
store.disconnect()?;
```

### Error Handling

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
product-os-store = { version = "0.0.47", default-features = false, features = ["sqlx_postgres_relational_store"] }
```

```toml
# Full installation with all backends
[dependencies]
product-os-store = { version = "0.0.47", features = [
    "redis_key_value_store",
    "redis_queue_store",
    "sqlx_postgres_relational_store",
    "sqlx_sqlite_relational_store"
] }
```

### Testing

Use the Sink implementations for testing without external dependencies:

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use product_os_store::{KeyValueStore, KeyValueKind};

    #[test]
    fn test_key_value_operations() {
        let config = KeyValueStore {
            enabled: true,
            kind: KeyValueKind::Sink, // No-op implementation
            host: "localhost".to_string(),
            port: 0,
            secure: false,
            db_number: 0,
            db_name: None,
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
        };

        let mut store = ProductOSKeyValueStore::try_new(&config).unwrap();
        assert!(store.connect().is_ok());
    }
}
```

## Performance Considerations

- **Connection Pooling**: Relational stores use connection pooling internally
- **Async Operations**: Relational stores are fully async for better performance
- **Memory Efficiency**: String operations use efficient formatting and minimize allocations
- **Feature Flags**: Only compile what you need

## Security

PostgreSQL TCP connections require certificate-chain and hostname verification.
Store forces SQLx `verify-full` for TCP connections. An explicit connection URL
with `sslmode=disable` is accepted only for a literal loopback address when
`secure` is false. Unix socket URLs are rejected by this connection path.

SQLx 0.8.6 constructs its own AWS-LC TLS provider. Installing the Product OS
restricted provider alone does not constrain SQLx's algorithms. A local provider proof tests a proposed
patch with PostgreSQL 18. Published consumers need a supported distribution
strategy for that patch before this path can be used for quantum-only TLS.

- SQL injection protection through input validation
- TLS support for Redis connections
- Secure password handling (passwords not logged)
- Input sanitization in query builder

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```

### Structured storage diagnostics

Hook-aware store wrappers require backend, operation, outcome, duration, reason,
reviewed explanation, and stage on success events. Successful calls use
`stage=backend_returned` and operation-specific reasons such as `write_returned`.
`backend_scope` and `backend_explanation` distinguish sink no-op acknowledgments,
volatile memory, local files, configuration-dependent SQLite, and remote servers.
The existing `outcome=succeeded` means the call returned successfully; it does not
prove durable persistence, affected rows, queue delivery, or business completion.
No keys, values, SQL, paths or connection settings are included. Failures also
require a stable reason, reviewed explanation, and stage. `error_kind` remains available for existing consumers and now preserves
recognized driver causes. SQLx SQLite/PostgreSQL paths retain pool timeout/closure,
constraint, missing-row, decode, I/O, TLS, protocol, and configuration categories
without copying SQL, values, connection strings, or driver messages into events.

`ProductOSStoreError` adds `BackendError` and `TransactionError`; downstream
exhaustive matches must handle these variants. Original driver text is retained
for callers, not exported by the event emitter. A failed transaction preserves its
primary error and whether rollback succeeded. A rollback failure adds its own
reason/explanation rather than replacing the original error. The standard error
source points to the primary transaction error.

Default tracing policies keep successful operations at Debug. Expected constraint,
missing-row, and unsupported-capability rejections use `operation.rejected` at Warn.
Infrastructure failures and failures with unsuccessful rollback use
`operation.failed` at Error. Consumers should validate their policy against
`events::ALL`, including optional rollback fields. Legacy string-bearing error
variants remain supported and receive reviewed category-level guidance.

Redb-backed memory/file key-value and queue operations also retain typed engine
causes: missing tables/values, locks, corruption, format upgrades, type mismatch,
oversized values, and I/O failures. File-open failures identify missing paths
without exporting the configured location. Disconnected handles and invalid search
patterns have separate reasons. Missing-table detection no longer relies on matching
formatted debug text. Queue metadata failures are reported explicitly; these logging
changes do not claim to repair the existing queue initialization/indexing behavior.

Redis diagnostics distinguish authentication, permission, timeout, refused/dropped
connections, busy/unavailable clusters, topology changes, read-only servers,
transaction aborts, missing scripts, malformed responses, and invalid client
configuration. Nil queue reads emit `operation.empty` at Debug; missing key-value
entries remain Warn rejections. Empty polling preserves the existing caller-facing
error result. Raw Redis messages and stored values are excluded from these events.
The Redis engines expose `try_new`, used by the unified fallible constructors.
Legacy engine `new` remains a panicking compatibility API with a fixed message.
Tests cover typed driver errors, decoding, configuration, and consumer policies;
live Redis/TLS integration is still outstanding.


Relational wrappers also observe polled-future interruption and panic unwinding.
`operation.interrupted` is Info with `reason=future_dropped` and
`outcome=unconfirmed`; `operation.panicked` is Error with `reason=panic_unwind`.
Both retain backend, operation, wrapper stage and elapsed time. Dropping an
unpolled future emits nothing. The wrapper cannot identify the driver's pending
substage or prove rollback, durable effects or retry safety. Aborts, process
termination and direct engine calls outside the hook-aware wrapper are not
covered by this guard. Existing execution, cancellation and rollback behavior is
unchanged.

Coverage includes raw and typed query/mutation/schema/count methods, connection
methods and both transaction APIs. The deprecated sequential batch uses
`operation=batch` and its success explanation explicitly states that it is not
transaction-wrapped. Generic `get_one`/`get_all` separately report
`operation=decode_rows`, `stage=row_mapping` after the backend read returns;
caller conversion errors and unwinding are therefore distinguishable from
backend read errors. Completion disarms observation before invoking a consumer,
so a consumer panic is not misclassified as an unfinished backend operation.
