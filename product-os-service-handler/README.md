# Product OS : Service Handler

[![Crates.io](https://img.shields.io/crates/v/product-os-service-handler)](https://crates.io/crates/product-os-service-handler)
[![Documentation](https://docs.rs/product-os-service-handler/badge.svg)](https://docs.rs/product-os-service-handler)
[![Rust 1.94+](https://img.shields.io/badge/rust-1.94%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-service-handler)

Product OS Service Handler registers FeathersJS-style HTTP services over a Product OS relational store. It provides collection and item routes, query conversion helpers, and pagination, filtering, sorting, and field selection.

## Feature flags

| Feature | Purpose |
|---|---|
| `default` | Enables `service_handler` and the Tokio, Router, Store, Command Control, Capabilities, Configuration, Security, and query support used by the service handler. |
| `service_handler` | Enables the public CRUD handler API and its required dependencies. It is enabled by default. |
| `postgres_store` | Enables `service_handler` and the PostgreSQL backend through Product OS Store. |
| `sqlite_store` | Enables `service_handler` and the SQLite backend through Product OS Store. |

The default feature set does not select a database driver. Configure the Product OS controller with a Store backend and enable the matching backend feature in this crate. A build with `default-features = false` and no selected features compiles without the public handler API.

## Installation

```toml
[dependencies]
product-os-service-handler = { version = "0.0.24", features = ["postgres_store"] }
```

Use `features = ["sqlite_store"]` for SQLite. Keep the crate version aligned with the Product OS dependency set used by your application.

## Register a service

Create a handler with the configured controller, then register it with a Product OS Router:

```rust,no_run
use std::sync::Arc;

use parking_lot::Mutex;
use product_os_command_control::ProductOSController;
use product_os_routing::ProductOSRouter;
use product_os_service_handler::ProductOSServiceHandler;

async fn register_users(
    controller: Arc<Mutex<ProductOSController>>,
    router: &mut ProductOSRouter,
) {
    let users = ProductOSServiceHandler::new(
        "users".to_owned(),
        "/api/users".to_owned(),
        "users".to_owned(),
        "id".to_owned(),
        controller,
    );

    users.load_service(router).await;
}
```

The controller must be configured with the relational Store and database backend before the handler is created. `with_log_trace` can attach an application-owned event hook when registering the service.

## Routes and operations

For a service mounted at `/api/users`, the handler registers:

| Method | Route | Operation |
|---|---|---|
| `GET` | `/api/users` | Find records. |
| `POST` | `/api/users` | Create a record. |
| `GET` | `/api/users/:id` | Get a record. |
| `PATCH` | `/api/users/:id` | Update selected fields. |
| `DELETE` | `/api/users/:id` | Remove a record. |
| `PUT` | `/api/users/:id` | Reserved for full replacement; currently returns `501 Not Implemented`. |

The find endpoint supports `$limit`, `$skip`, `$sort`, `$select`, comparison operators (`$lt`, `$lte`, `$gt`, `$gte`, `$ne`, `$in`, `$nin`), `$or`, and `*` wildcard matching.

## Query conversion

The crate exports helpers to convert between URL query strings and JSON values:

```rust
use product_os_service_handler::{
    object_to_query_string, query_string_to_object, query_to_object,
};

let query = query_to_object(vec![("name".to_owned(), "Avery".to_owned())]);
let _parsed = query_string_to_object("age[$gte]=18".to_owned());
let query_string = object_to_query_string(query, String::new());
```

## Documentation

Full API documentation is available at [docs.rs](https://docs.rs/product-os-service-handler). The generated documentation includes the query conversion API and service registration details.

## Testing

Run checks from the repository root:

```bash
cargo check --release --manifest-path product-os-service-handler/Cargo.toml
cargo test --release --manifest-path product-os-service-handler/Cargo.toml
```

## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).


### CRUD diagnostics

Inject the host hook with `with_log_trace`. Find, get, create, update, patch, and
remove now emit a handler outcome with operation, relational backend, stage,
reason, reviewed explanation, elapsed duration, and observed HTTP status.
Storage failures retain `ProductOSStoreError::diagnostic_detail()` without
exporting driver messages. Query validation, row conversion, missing records,
and unsupported operations have distinct reasons. A recorded row-conversion
failure followed by a successful response is reported as degraded. A dropped
operation scope emits completion-unobserved with no invented HTTP status or
rollback claim.

The tracing adapter's service-handler policy is included in the shared server
resolver: successful handler outcomes use Info, rejection/degradation uses Warn,
and failures use Error. The `backend` field identifies sink execution, which does
not persist data. A successful response summary does not confirm client delivery.
No dynamic service name, route, identifier, query, row, or request payload is
copied into these events.

Create now rejects non-object JSON and numbers outside its supported signed
64-bit integer representation with HTTP 400 instead of panicking. Other existing
HTTP error mappings remain unchanged, including some query-type errors returning
500. Workspace patches align local dependencies with the updated logging and
storage APIs; downstream releases still need coordinated version updates.

Route-registration success is emitted at the actual immutable registration
boundary after routes are added, including direct Feature registration. A missing
controller emits a registration rejection instead of silently doing nothing.
Unsupported mutable registration emits a rejection before its existing panic;
that API's panic behavior is unchanged. Feature requests report their 501 outcome
without logging action names, input, or version strings.

Malformed pagination, sort, and selection controls return conversion errors
instead of panicking. Find returns a diagnosed 400. Get retains its existing
conversion-error fallback to default selection and sorting and now emits a
separate degradation event before the final lookup outcome. The fallback event
has no HTTP status because the lookup has not completed yet.

Remaining coverage includes extractor failures before handlers run, duplicate
route registration and router panics, mutable-registration runtime testing,
other nested query-operator conversions, per-result counts, transaction/rollback
summaries, real database fault injection, source pointers, optional stack reports,
and application-specific host filter/delivery verification. Sink tests are not
persistence tests.
