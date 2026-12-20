# Product OS : Capabilities

[![Crates.io](https://img.shields.io/crates/v/product-os-capabilities)](https://crates.io/crates/product-os-capabilities)
[![Documentation](https://docs.rs/product-os-capabilities/badge.svg)](https://docs.rs/product-os-capabilities)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-capabilities)

Traits and registries for server features and background services.

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `std_base` | Yes | Standard library support via `no-std-compat/std` and `product-os-routing/std`. Required for the `Feature` trait and feature registry. |
| `framework_axum` | No | Use Axum as the underlying HTTP framework (forwarded to `product-os-routing`). |
| `framework_flow` | Yes | Use Flow as the underlying HTTP framework (forwarded to `product-os-routing`). |
| `feature_service` | No | Enables the `FeatureService` combined trait for components that are both features and services. |

The `default` feature set is `["std_base", "framework_axum"]`.


## Installation

```toml
[dependencies]
product-os-capabilities = "0.0.40"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

The defaults select Flow. For Axum, disable defaults and enable `std_base` and `framework_axum`.

## Features

Product OS Capabilities supports a modular architecture for building server applications:

- **Feature Registry**: Register HTTP-handling features with path-based routing
- **Service Registry**: Manage lifecycle of background services
- **Trait-Based Design**: Implement `Feature` and `Service` traits for your components
- **Mutable & Immutable Patterns**: Support both shared (`Arc<dyn Trait>`) and exclusive (`Arc<Mutex<dyn Trait>>`) access
- **Error Handling**: Typed errors (`ServiceError`, `FeatureError`)
- **no_std Support**: Can be used in `no_std` environments (with `alloc`)

## Usage

### Registering Features

Implement `Feature` and register it with a `product_os_routing::ProductOSRouter`.
Use the portable response and handler types from `product_os_routing::shared`.
Select the same framework feature in the application and its integrations.

### Managing Services

```rust
use product_os_capabilities::{Services, Service, async_trait};
use std::sync::Arc;

#[async_trait]
impl Service for MyService {
    fn identifier(&self) -> String {
        "my-service".to_string()
    }

    fn key(&self) -> String {
        "my-service-key".to_string()
    }

    async fn start(&self) -> Result<(), ()> {
        // Start service
        Ok(())
    }

    async fn stop(&self) -> Result<(), ()> {
        // Stop service
        Ok(())
    }

    // ... other required methods
}

// Register and manage services
let mut services = Services::new();
let my_service = Arc::new(MyService::new());

services.add(my_service).await;

// Control service lifecycle
if let Some(service) = services.get_mut("my-service") {
    service.start().await?;
    service.stop().await?;
}
```

### Error Handling

```rust
use product_os_capabilities::{ServiceError, FeatureError};

match features.add(feature, base, &mut router).await {
    Ok(_) => println!("Feature registered successfully"),
    Err(FeatureError::LockTimeout) => eprintln!("Failed to acquire lock"),
    Err(FeatureError::RouterInsertError { identifier, path, details }) => {
        eprintln!("Router error for {}: {}", identifier, details);
    }
    Err(e) => eprintln!("Error: {}", e),
}
```

## Documentation

Full API documentation is available at [docs.rs/product-os-capabilities](https://docs.rs/product-os-capabilities).

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
cargo doc --release
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
