# Operations Runbook

Mount a 32-byte root-secret file read only by the KMS process. Back up the encrypted keyring and
the root secret through independent protected channels: losing either makes evidence unrecoverable.
Never place the root key in repository configuration, logs, command lines, or diagnostics.

Terminate TLS only at a trusted listener and construct authenticated request contexts from a
validated JWT whose issuer, audience, tenant/run, and permitted action claims are checked. Rotate
scope keys through the explicit rotate operation; run rewrap as a controlled maintenance job,
retain old versions until all required ciphertext is rewrapped, and audit every action.

Alert on provider-unavailable/circuit-open results, JWT validation failures, persistence failures,
and anomalous rotate or decrypt volumes. Export only operation counts, latency, result classes,
and key versions—never identities beyond approved workload labels, plaintext, ciphertext, or keys.

## Deployment and recovery

The root file must be a regular file with owner-only permissions (`0400` or `0600`); startup
rejects group/world-readable root files. Run as a dedicated non-root account, mount the root
secret read-only, and place the encrypted keyring on durable storage writable only by that
account. The service listener must terminate TLS itself or pass an authenticated `VerifiedTls`
marker from an adjacent trusted TLS listener. Do not rely on `X-Forwarded-Proto`.

Back up the encrypted keyring and root secret independently, encrypt both backup channels, test a
restore in an isolated environment, and record the keyring checksum plus recovery time. Recovery
requires the exact root secret and keyring snapshot; corruption is fail-closed. During rotation,
rotate one scope, retain previous versions, rewrap all retained evidence, verify decrypts, then
retire old provider versions under the retention policy.

Export audit events to an append-only protected sink and metrics to the deployment collector.
The built-in events contain operation/outcome/latency only. Configure alerts for circuit-open,
rate-limit spikes, JWKS refresh failure, unavailable providers, keyring load failure, and rotate
or decrypt anomalies.
