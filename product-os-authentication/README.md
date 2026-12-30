# Product OS Authentication

[![Crates.io](https://img.shields.io/crates/v/product-os-authentication)](https://crates.io/crates/product-os-authentication)
[![Documentation](https://docs.rs/product-os-authentication/badge.svg)](https://docs.rs/product-os-authentication)
[![Rust 1.94+](https://img.shields.io/badge/rust-1.94%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-authentication)

User authentication, identity storage, and HTTP integrations.

## Feature flags

| Feature | Default | Description |
|---------|---------|-------------|
| `core_authentication` | yes | User model, password/email auth, config, store |
| `capabilities_integration` | no | HTTP Feature handlers via `product-os-router` |
| `framework_flow` | yes | Selects the Flow framework |
| `framework_axum` | no | Selects the Axum framework |
| `pathway-service` | yes | Flow service execution through Pathway |
| `tower-service` | no | Flow service execution through Tower |
| `authentication_layer` | no | Command-control integration layer |
| `platform` | no | `core_authentication` + capabilities + auth layer |
| `issue_token` | no | Token issuance integration |
| `passkeys` | no | ML-DSA-65-only WebAuthn-compatible passkeys |
| `outbound_messaging` | no | Injected provider-backed email-code delivery |
| `email_code_auth` | no | Email-code delivery integration |
| `postgres_relational_store` | no | PostgreSQL row decode for auth store |
| `sqlite_relational_store` | no | SQLite row decode for auth store |

**`default` features:** `core_authentication`, `framework_flow`, `pathway-service`

Framework and Flow service selection are separate. The default uses Flow with
Pathway service execution. To use the Tower-backed Flow service, disable
defaults and select `framework_flow,tower-service`; select `framework_axum` for
Axum. The framework choices are mutually exclusive.

## Passkey support and migration

The `passkeys` feature implements the WebAuthn relying-party ceremony format
with COSE algorithm `-49` (ML-DSA-65) only. Registration accepts `fmt=none`
attestation and an AKP COSE key. Assertions are verified by
`product-os-security`. The server rejects classical COSE algorithms and keys.
Browser and authenticator support for ML-DSA-65 is still required and is not
available in every platform implementation.

Attach the host's event hook with `PasskeyAuth::with_log_trace` after opening
the service. Passkey operations report categorized rejection, storage failure,
return timing and interrupted waits. Events exclude cookies, grants, credentials,
challenges, email addresses and assertion data. A returned operation does not
confirm delivery of an email or rollback of earlier writes.

Classical OIDC and SAML federation modules have been removed. Configure `PasskeyConfig`
with an HTTPS origin, RP ID, and exact email allowlist. Create a single-use bootstrap
grant from a trusted local administration path, then register the passkey at
`/auth/login`.

For a service available at unrelated hostnames, keep the primary host in
`PasskeyConfig` and pass additional `PasskeyRelyingParty` values to
`PasskeyAuth::open_with_relying_parties`. Each RP ID accepts only its listed
HTTPS origins. WebAuthn credentials remain scoped to their RP IDs, so a user
registers a credential separately at each hostname.

Protect the SQLite credential database with local filesystem controls. Version-1 classical
credential records and their sessions are invalidated when the passkey schema upgrades to
version 2.

The `federation` configuration retains the OIDC and SAML configuration fields
for migration. Providers must remain disabled until a supported integration is
available. Validation rejects enabled providers and duplicate or empty IDs.
Treat serialized configuration as secret material because it can contain client
secrets and SAML private keys.

Authentication attempt counters use the configured `ProductOSRelationalStore` backend,
with hashed account scopes and atomic updates shared across instances. Passkey email,
enrollment, login-completion, and credential-management limits are scoped to the account
and use the same store interface.

Discoverable login options are requested before the account is known, so protect that
endpoint with gateway limits. Login challenges are authenticated and expire without
occupying the pending registration pool. Successful assertions consume the challenge in
the credential database to prevent replay.

Restarting an instance invalidates its outstanding login challenges. Store failures deny
the limited operation rather than falling back to local counters. `PasskeyAuth::open` is
asynchronous and takes an already-connected `Arc<ProductOSRelationalStore>` for these
counters.

## Installation

```toml
[dependencies]
product-os-authentication = "0.0.23"
```

## Documentation

Full API documentation is available at [docs.rs/product-os-authentication](https://docs.rs/product-os-authentication).

## Overview

Authentication and user management for Product OS password auth, email tokens, token issuance, and user lifecycle management.

## Identity Model

Each identity uses a string provider ID.

- `password`. Local password auth (`PROVIDER_PASSWORD`)
- `email`. Email codes and magic links (`PROVIDER_EMAIL`)
- `one_time_code`. Numeric or custom one-time codes and PINs (`PROVIDER_ONE_TIME_CODE`)

```rust
use product_os_authentication::{ProductOSUser, PROVIDER_PASSWORD};

let user = ProductOSUser::new_with_password(
    "user@example.com".into(),
    "activation_token".into(),
    serde_json::json!({"name": "Alice"}),
    "secure_password".into(),
)?;

assert_eq!(user.get_identity(PROVIDER_PASSWORD)?, "user@example.com");
```

## Ephemeral code configuration

Configure OTP/PIN login, email codes, and account activation tokens under `authentication`:

```json
{
  "authentication": {
    "oneTimeCode": {
      "length": 6,
      "characters": "0123456789",
      "expiryMinutes": 8,
      "allowUserCreation": false,
    },
    "emailCode": {
      "length": 32,
      "characters": "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789",
      "expiryMinutes": 8,
      "allowUserCreation": false,
    },
    "emailAllowlist": {
      "enabled": true,
      "emails": ["user@example.test"]
    },
    "activation": {
      "length": 32,
      "expiryMinutes": 8
    }
  }
}
```

| Setting | Default | Purpose |
|---------|---------|---------|
| `length` | 6 (OTP) / 32 (email, activation) | Code length |
| `characters` | digits / alphanumeric | Allowed code alphabet |
| `expiryMinutes` | 8 | Code lifetime |
| `allowUserCreation` | `false` | Create user on init when email is unknown |

New users created via ephemeral flows are promoted to **`Provisioned`** after successful verification. Sign-in and activation codes are Argon2-hashed before persistence, single-use, and never included in HTTP init responses. Account-scoped rate limits use the configured `ProductOSRelationalStore` backend and are shared across instances. Deployments should also enforce edge rate limits.

`emailAllowlist` is an exact-address authentication capability shared by password,
email-code, one-time-code, account creation, and activation. Matching trims surrounding
whitespace and folds case. It does not expand entries into domains or rewrite
provider-specific aliases.

When the capability is enabled, configuration must contain at least one unique address.
Use `auth.is_email_allowed(email)` to apply the same policy in application routes that
perform their own identity checks.

## Outbound email delivery

Enable the optional `outbound_messaging` feature to inject a
`product-os-messaging::OutboundProvider`. `ProductOSAuthentication::init_email_code`
uses the configured provider to deliver generated sign-in code content while
keeping the generated code available only to trusted service callers. HTTP
handlers always hide the code.

Configure `SmtpEmailProvider` from `SMTP_HOST`, `SMTP_PORT` (default `587`),
`SMTP_USERNAME`, `SMTP_APP_PASSWORD`, and `SMTP_FROM_EMAIL`, then inject it with
`with_message_provider`. SMTP AUTH is sent only after required STARTTLS. The
`SMTP_SECURITY=loopback` mode is restricted to localhost/loopback and sends no
credentials. It is intended only for a trusted local relay.


## User access tokens

With `issue_token` enabled, login signs an ML-DSA-65 access token for the authenticated
user using the configured token signing key. Configure a nonempty `audience` and
explicitly list permitted `userAccessScopes`. The list defaults to empty and is
independent of the service's `defaultScope`.

Consumers must verify the signature, issuer, audience, expiry and `token_use=access`, and
authorize the user identified by `sub` for the requested action. The
`/user/authenticate/verify` endpoint also checks the local session for logout and account
status. Consumers that only validate the signature must account for revocation separately.

Existing service tokens previously returned by login may remain valid at their
issuer until revoked or expired. Revoke affected tokens at the issuer and review
service access logs. Existing sessions using the old token format require login
again.

## HTTP API (with `capabilities_integration`)

| Method | Path | Purpose |
|--------|------|---------|
| POST | `/user/authenticate/init` | `{ "method": "one_time_code" \| "email_code", ... }` |
| POST | `/user/authenticate` | `email_password`, `email_code`, `one_time_code` |

## Database setup

```rust
use product_os_authentication::{setup_auth_store, ProductOSAuthentication, Authentication};
use std::sync::Arc;

let auth = Arc::new(ProductOSAuthentication::new(&config, store.clone(), None, String::new()));
setup_auth_store(store, config.scopes.clone(), auth).await?;
```

**Breaking change:** identity storage uses string-keyed maps. Re-run `setup_auth_store()` and re-seed users after upgrading.

## Passkey database migration

Opening a version-1 passkey database disables all classical credentials and
revokes existing sessions. It retains allowlisted user records, enables
one-time bootstrap enrollment, and migrates to the ML-DSA-65-only schema.
After migration, issue a new local bootstrap grant and register quantum-capable
credentials. OIDC and SAML configuration is no longer part of
`Authentication`.

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Operational logging

Use `new_with_log_trace` to supply a consumer hook. Account creation,
email-code delivery, activation and password operations report their outcomes
and typed storage causes. Events exclude identities and raw database errors.

Code flows distinguish missing, malformed, expired and mismatched codes in
diagnostics. Public authentication errors remain generic. Provider acceptance
does not confirm email delivery.

Account and session events include the affected-row count and elapsed time.
A zero count does not confirm an update. Logout reports local writes and remote
revocation separately. A dropped operation has an unconfirmed outcome.
