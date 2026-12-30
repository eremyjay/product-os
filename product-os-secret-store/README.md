# Product OS : product-os-secret-store

This crate is workspace-only at version 0.0.1 and is marked `publish = false`.

A Rust library and CLI for named secrets. The store supports encrypted files, macOS Keychain, systemd credentials, Linux Secret Service, PKCS#11-wrapped file keys, HashiCorp Vault KV v2, OpenBao KV v2, and Azure Key Vault.

[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

## Scope

The store is intended for applications that need named credentials and optional local lifecycle metadata. Providers require their own operating-system or service permissions. This checkout uses path dependencies and does not publish the crate automatically.

## Installation

```toml
[dependencies]
product-os-secret-store = { path = "../product-os-secret-store" }
```

## Lifecycle management

Add an optional `lifecycle` object to any writable provider configuration. Use a dedicated, existing directory owned by the service user with mode 0700.

```json
{
  "backend": "encrypted_file",
  "namespace": "vaultsync",
  "directory": "/private/path/vaultsync/secrets",
  "root_key_file": "/private/path/vaultsync/root.key",
  "keyring_file": "/private/path/vaultsync/keyring.json",
  "lifecycle": {"directory": "/private/path/vaultsync/lifecycle"}
}
```

All clients of a managed store must use the same lifecycle directory and provider configuration. The directory contains metadata, an advisory lock, an append-only-by-convention JSON audit log, and recovery journals. Secret values stay in the provider. The store serializes operations across processes sharing the directory. The audit log records operation names, logical secret names, times and outcomes without values. It is locally writable and is not tamper-evident. Forward it to an independently protected audit system when required.

Each write retains a new version. Rollback copies the selected value into a new current version. Expiration blocks reads of the current version. Explicit historical reads and rollback remain available for recovery. Deletion removes managed versions from the provider, subject to its retention rules. Azure soft deletion and purge protection may retain data. Deleting Vault KV metadata permanently deletes its versions. Retain backups of the metadata directory and provider data together. Run `recover` after an interrupted write or deletion. It removes unreferenced entries recorded in the journal and resumes pending deletions. If a provider is unavailable, recovery stops and retains the pending work for retry.

The library offers `list`, `get_version`, `rollback`, `set_policy`, `rotate_with`, `rotate_due`, `recover`, and `adopt`. `rotate_with` accepts an application-supplied issuer callback. The callback runs under the store lock and must not re-enter the store. Applications are responsible for coordinating issuer changes and consumer reloads.

## CLI

Build with `cargo build --release --manifest-path public/product-os-secret-store/Cargo.toml`. The commands below take a configuration path first. Secret values are never printed.

```sh
product-os-secret-store CONFIG put-file NAME PRIVATE_FILE
product-os-secret-store CONFIG put-file NAME PRIVATE_FILE --replace
product-os-secret-store CONFIG generate-token NAME
product-os-secret-store CONFIG check NAME
product-os-secret-store CONFIG adopt NAME
product-os-secret-store CONFIG list
product-os-secret-store CONFIG rollback NAME VERSION --confirm
product-os-secret-store CONFIG policy NAME TTL_SECONDS none
product-os-secret-store CONFIG policy NAME TTL_SECONDS ROTATION_SECONDS --generate-token
product-os-secret-store CONFIG policy-issuer NAME TTL_SECONDS ROTATION_SECONDS /absolute/issuer --confirm
product-os-secret-store CONFIG rotate-due
product-os-secret-store CONFIG watch-rotation 60
product-os-secret-store CONFIG recover
product-os-secret-store CONFIG delete NAME --confirm
```

Use `none` for no expiry. Automatic generation requires an explicit token policy and a positive rotation interval shorter than the TTL when a TTL is set. `watch-rotation` checks periodically. A systemd timer can instead invoke `rotate-due`. A token policy generates local random hexadecimal tokens. An issuer policy calls the configured trusted executable. Neither restarts consumers. Configure rotation only when consumers can reload or are coordinated with the new value. Paired Vaultsync tokens and peer keys require a coordinated rollout.

The issuer receives one JSON object on standard input with a base64-encoded `current` field. It returns one JSON object on standard output with a base64-encoded `value` field. Standard error is suppressed and the command has a 60-second timeout. The executable receives the current secret and must be trusted and protected from modification. Issuers must support overlapping credentials or an independently recoverable, idempotent rotation procedure. A crash or provider write failure after the issuer changes an external credential can otherwise leave the stored value out of date. Revoke old credentials only after the new version is stored and consumers have switched.

`adopt` copies an existing unmanaged provider entry into managed history and retains the original. Enable the lifecycle configuration only after importing or adopting the required names. There is no fallback to unmanaged entries. Verify recovery before removing original entries.

## Providers

### Encrypted files

Provision an independent random 32-byte root key in an owner-only file. Create the secrets and keyring parent directories with mode 0700. The keyring is created on the first write. Back up the root key and keyring securely in separate locations. All keyring writers must use the same store lock. Losing the root key or keyring can make the secrets unrecoverable.

For a systemd service, use `"root_key_credential": "secret-store-root"` instead of
`root_key_file`. The store reads the named key from `CREDENTIALS_DIRECTORY`, supplied
by `LoadCredentialEncrypted=`. Exactly one of these fields must be present. The
service and any administrative writer must load the same credential.

### macOS Keychain

```json
{"backend":"macos_keychain","service":"product-os.vaultsync"}
```

Access depends on the login Keychain and its permissions. Background processes may need an unlocked login session.

### systemd credentials

```json
{"backend":"systemd_credentials"}
```

The store reads owner-only files from `CREDENTIALS_DIRECTORY`, supplied by `LoadCredential=` or `LoadCredentialEncrypted=`. An explicit absolute `directory` is also accepted. This provider is read-only. Provision and rotate its credentials through systemd.

### Linux Secret Service

```json
{
  "backend":"linux_secret_service",
  "service":{
    "executable":"/usr/bin/secret-tool",
    "service":"product-os.vaultsync",
    "lock_directory":"/private/path/vaultsync/locks"
  },
  "lifecycle":{"directory":"/private/path/vaultsync/lifecycle"}
}
```

Install libsecret's `secret-tool` and use a running, unlocked desktop Secret Service. Binary values are encoded for storage. Use lifecycle mode for create-only writes. The command-line interface cannot safely distinguish a missing item from an unavailable service, so unmanaged `put_new` reports unsupported. Provider writes may prompt for desktop authentication.

### Hardware-protected file keys

```json
{
  "backend":"hardware_file",
  "namespace":"vaultsync",
  "directory":"/private/path/vaultsync/secrets",
  "keyring_file":"/private/path/vaultsync/keyring.json",
  "hardware":{
    "wrapped_root_file":"/private/path/vaultsync/wrapped-root",
    "public_key_uri":"pkcs11:object=vaultsync-public;type=public",
    "private_key_uri":"pkcs11:object=vaultsync-private;type=private",
    "openssl":"/absolute/path/to/openssl",
    "provider":"pkcs11prov"
  }
}
```

Provision a non-exportable RSA key pair on the hardware and configure OpenSSL 3 with its PKCS#11 provider and secure authentication. PINs in URIs are rejected. The provider must support RSA-OAEP with SHA-256. Run `product-os-secret-store CONFIG init-hardware` once to generate and wrap the root key. The command refuses to overwrite an existing wrapped root or keyring. The hardware unwraps the root in memory for use by the file key manager. Bulk encryption runs in software. The root is present in process memory during use. Keep a recovery plan for hardware loss and back up the wrapped root and keyring.

### HashiCorp Vault and OpenBao

```json
{
  "backend":"hashicorp_vault",
  "vault":{
    "address":"https://vault.example.org",
    "mount":"secret",
    "prefix":"vaultsync",
    "token_file":"/private/path/vault-token",
    "ca_file":"/private/path/ca.pem"
  }
}
```

Use `"backend":"openbao"` for OpenBao KV v2. The optional `ca_file` supplies a PEM trust bundle in place of the default public roots. The token file must be owner-only. Refresh it externally as needed. The provider stores binary values as base64 in the KV field `value`. Writes use KV v2 check-and-set. Replacing a value requires read access to its metadata. Deletion removes the key's metadata and all versions. Limit the token policy to the configured mount and prefix.

### Azure Key Vault

```json
{
  "backend":"azure_key_vault",
  "vault":{
    "address":"https://myvault.vault.azure.net",
    "namespace":"vaultsync",
    "token_file":"/private/path/azure-access-token",
    "ca_file":"/private/path/ca.pem"
  },
  "lifecycle":{"directory":"/private/path/vaultsync/lifecycle"}
}
```

Supply a current Key Vault access token in an owner-only file and refresh it externally. Names are mapped deterministically to Azure-compatible names using the namespace and logical name. The optional CA bundle replaces the default public roots. Azure's set API lacks an atomic create-only condition, so unmanaged `put_new` reports unsupported. Lifecycle mode uses random provider names. Azure deletion follows the vault's soft-delete and purge-protection policy.

Remote providers require HTTPS and do not follow redirects. Provider tokens and error response bodies are never logged. Network access, credentials and access policies must be provisioned separately.

## Protocol references

- [HashiCorp Vault KV v2 API](https://docs.hashicorp.com/vault/api-docs/secret/kv/kv-v2)
- [OpenBao KV v2](https://openbao.org/docs/secrets/kv/kv-v2/)
- [Azure Key Vault Set Secret](https://learn.microsoft.com/rest/api/keyvault/secrets/set-secret/set-secret)
- [Linux secret-tool](https://manpages.debian.org/trixie/libsecret-tools/secret-tool.1.en.html)
- [OpenSSL pkeyutl](https://docs.openssl.org/master/man1/openssl-pkeyutl/)

## Documentation

Build the Rust API documentation from this package directory.

```sh
cargo doc --release --no-deps
```

## Testing

```sh
cargo test --release
```

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
