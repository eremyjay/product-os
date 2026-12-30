# Provider Author Guide

Implement `KeyManager` in a separate crate; do not copy policy, retry, auditing, or telemetry
into a provider. Convert the provider's envelope format to `Envelope`, preserve the supplied
`RequestContext` as authenticated context, and return only `KeyManagementError` classifications.

Wrap the provider with `pipeline` and the host's maintained middleware layers. A conforming
provider must prove: scoped round trips, ciphertext tamper rejection, old-version decryption
after rotation, explicit rewrap, and no key/ciphertext material in error or audit output.

OpenBao/Vault Transit, AWS KMS, GCP KMS, Azure Key Vault, and internal HSM adapters belong in
their own crates and may add vendor authentication only through a credential middleware layer.

## Required conformance test

Every adapter must call `product_os_key_management::conformance::verify` against an isolated test
key and two different request scopes. The harness proves scoped round trips, tamper rejection,
old-version decryption after rotation, and explicit rewrap. Add provider-specific tests for
credential expiry, provider error classification, cancellation/deadline propagation, and any
vendor key-policy mapping. Never use a production key, cloud account, or real evidence in this
test suite.

Map only stable outcomes: denied calls to `Unauthorized`, malformed inputs to `Invalid`, and
transient vendor/network failures to `Unavailable`. Keep native ciphertext opaque inside the
adapter; neither errors, metrics, nor audits may include it.
