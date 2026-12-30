# Product OS Service Handler

[![Crates.io](https://img.shields.io/crates/v/product-os-service-handler)](https://crates.io/crates/product-os-service-handler)
[![Documentation](https://docs.rs/product-os-service-handler/badge.svg)](https://docs.rs/product-os-service-handler)
[![Rust 1.94+](https://img.shields.io/badge/rust-1.94%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-service-handler)

Service Handler registers FeathersJS-style HTTP services backed by a Product OS
relational store. It supports collection and item routes, pagination, filtering,
sorting, field selection, and query conversion.

## Feature flags

| Feature | Purpose |
|---|---|
| `default` | Enables `service_handler` and the Tokio, Router, Store, Command Control, Capabilities, Configuration, Security, and query support used by the service handler. |
| `service_handler` | Enables the public CRUD handler API and its required dependencies. It is enabled by default. |
| `framework_flow` | Selects the Flow framework. |
| `framework_axum` | Selects the Axum framework. |
| `pathway-service` | Uses Pathway service execution with Flow. |
| `tower-service` | Uses Tower service execution with Flow. |
| `postgres_store` | Enables `service_handler` and the PostgreSQL backend through Product OS Store. |
| `sqlite_store` | Enables `service_handler` and the SQLite backend through Product OS Store. |

The default feature set does not select a database driver. Configure the Product OS controller with a Store backend and enable the matching backend feature in this crate. A build with `default-features = false` and no selected features compiles without the public handler API.

## Installation

```toml
[dependencies]
product-os-service-handler = { version = "0.0.29", features = ["postgres_store"] }
```

Use `features = ["sqlite_store"]` for SQLite. Keep the crate version aligned with the Product OS dependency set used by your application.

## Register a service

Create a handler with the configured controller, then register it with a Product OS Router:

```rust,no_run
use std::sync::Arc;

use parking_lot::Mutex;
use product_os_command_control::ProductOSController;
use product_os_router::ProductOSRouter;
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
| `PUT` | `/api/users/:id` | Reserved for full replacement. Currently returns `501 Not Implemented`. |

The find endpoint supports `$limit`, `$skip`, `$sort`, `$select`, and `$or`.
Comparison operators include `$lt`, `$lte`, `$gt`, `$gte`, `$ne`, `$in`, and `$nin`.
Use `*` for wildcard matching.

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

## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## CRUD diagnostics

Inject a hook with `with_log_trace`. Find, get, create, update, patch and remove
report the operation, backend, stage, reason, outcome, duration and HTTP status.
Events exclude service names, identifiers, queries, rows and request payloads.

Create rejects non-object JSON and numbers outside the signed 64-bit range
with HTTP 400. Find returns 400 for malformed pagination, sort and selection
controls. Get can fall back to default selection and sorting and emits a
degradation event when it does so.

Route registration reports acceptance or rejection. Unsupported mutable
registration reports a rejection before the existing panic. A response event
does not confirm delivery to the client.
