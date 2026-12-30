# Product OS : product-os-key-management

This crate is workspace-only at version 0.0.1 and is marked `publish = false`.

`product-os-key-management` provides scoped envelope encryption through an embedded encrypted
file keyring or a composable third-party provider. Master/root keys are supplied by deployment
through a mounted file and are never generated, persisted, or returned by this crate.

[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

The provider interface is intentionally vendor-neutral. Provider crates implement `KeyManager`
and compose `KeyManagerLayer` middleware for authorization, credentials, retry, circuit breaking,
rate limiting, auditing, and metrics. The base crate ships no cloud SDK.

The optional `service` feature exposes `/v1/encrypt`, `/v1/decrypt`, `/v1/rotate`,
`/v1/rewrap`, and `/v1/status` JSON routes. It validates bearer JWTs against either a mounted
JWKS file or an HTTPS JWKS URL with a bounded cache and stale-cache fallback. Routes require the
`VerifiedTls` marker that only a successful TLS listener may insert; do not mount this router on
an HTTP listener. JWT `issuer`, `audience`, expiry, tenant, and per-operation `actions` are all
validated before a request context is constructed.

`CredentialRefreshLayer`, `CircuitBreakerLayer`, `TenantRateLimitLayer`, and `MetricsLayer` are
maintained provider middleware. Supply layers in outer-to-inner order, normally authorization,
rate limiting, metrics, circuit breaker, credential refresh, retry, audit, then provider.
The retry layer makes a single attempt for rotation because a lost response may follow a
successful rotation. Check provider status before deciding whether to retry manually.

Enable `relay` to use `relay::RelayEvidenceEncryptor`, which serializes only the opaque envelope
for relay evidence storage; tenant and test-run are cryptographically bound as AEAD AAD.

## Scope

The file provider is intended for a single writer. Protect the root key and keyring with restricted filesystem permissions and back them up through your deployment key-custody process. Service routes require a verified TLS listener.

## Feature flags

| Feature | Default | Description |
|---|---|---|
| `embedded` | Yes | Identifies the embedded key-management configuration. |
| `service` | No | Enables the authenticated HTTP service adapter. |
| `relay` | No | Enables the relay evidence encryption adapter. |

## Installation

Use the crate from a Product OS checkout.

```toml
[dependencies]
product-os-key-management = { path = "../product-os-key-management" }
```

## Usage

Open an existing 32-byte root key file with restrictive permissions. The caller supplies the keyring path and an authenticated request context.

```rust
use product_os_key_management::{Envelope, FileKeyManager, KeyManager, RequestContext};

async fn encrypt(
    root_file: &std::path::Path,
    keyring_file: &std::path::Path,
    context: RequestContext,
    plaintext: Vec<u8>,
) -> product_os_key_management::Result<Envelope> {
    let manager = FileKeyManager::open(root_file, keyring_file)?;
    manager.encrypt(context, plaintext).await
}
```

## Documentation

See the [operations runbook](docs/OPERATIONS.md) and [provider author guide](docs/PROVIDER_AUTHOR_GUIDE.md).

## Testing

Run this crate’s checks from its package directory:

```bash
cargo test --release --package product-os-key-management
cargo check --release --package product-os-key-management
```

## License

Licensed under the [Apache License, Version 2.0](LICENSE) (SPDX `Apache-2.0`).
