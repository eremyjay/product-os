# Product OS Port Knock

`product-os-port-knock` grants temporary source-address access to configured
TCP and UDP ports after HMAC-SHA-256 single-packet authorization. The daemon
does not proxy application traffic. Linux enforcement uses nftables.
Administrator-run macOS deployments use a PF anchor and require an independent
lease-expiry job.

The crate includes the `pos-port-knock` daemon and its `knock` client mode.
The client waits for a readiness response before reporting success. Application
authentication remains the responsibility of the protected service.

macOS PF requires administrator management. Windows firewall enforcement is
not supported.

## Package contents

The crate includes the CLI and Rust interfaces for packets, policies, leases,
replay state, and firewall enforcement.

## Create keys and configure services

Generate a 256-bit HMAC key and securely copy it to each authorized client and
the server. Generated key files are created with owner-only permissions.

```sh
pos-port-knock keygen --method hmac --output laptop.key
pos-port-knock validate --config /etc/product-os-port-knock/config.toml
```

Start from [`examples/port-knock.toml`](examples/port-knock.toml). Each
credential has its own ID, method and key, allowed services, source CIDRs,
lease cap, and request-rate limit. Set `enabled = false` and run the revoke
command while the daemon is stopped to disable a credential and remove its
active leases.

## Linux

Run the daemon with `CAP_NET_ADMIN`. The example systemd unit uses a dedicated
`product-os-port-knock` account. Create the account and assign it owner-only access to the
key files and state directory before starting the service. It creates or replaces only the
feature-owned `inet product_os_port_knock` table.

The table rejects unauthorized SYN packets with TCP reset and unauthorized UDP datagrams
with an ICMP port-unreachable response. nftables element timeouts expire leases inside the
kernel, including while the daemon is stopped.

The configured UDP control port must also be reachable through any upstream
firewall. The service validates and binds the control socket but does not
rewrite unrelated host or cloud firewall rules. Review hook ordering on hosts
with custom nftables chains. An administrator's later drop rule can still deny
a granted connection.

An example systemd unit is in
[`examples/product-os-port-knock.service`](examples/product-os-port-knock.service).

## macOS PF

PF is suitable here only for administrator-managed self-hosted installations.
Apple does not consider PF a supported API for broadly distributed software.
distributed macOS builds require a Network Extension implementation.

1. Generate an anchor file: `pos-port-knock pf-rules --config config.toml --output /etc/pf.anchors/product-os-port-knock`.
2. Add `anchor "com.product-os/port-knock"` to `/etc/pf.conf` before broad
   pass rules. Do not replace or flush the rest of the PF ruleset.
3. Load the administrator-reviewed main PF ruleset, then validate the anchor
   with `pos-port-knock check-pf --config config.toml`.
4. Install the independent launchd expiry job from
   [`examples/com.product-os.port-knock-expire.plist`](examples/com.product-os.port-knock-expire.plist).
   Copy it to `/Library/LaunchDaemons`, review the installed paths, then load it
   with `launchctl bootstrap system /Library/LaunchDaemons/com.product-os.port-knock-expire.plist`.
5. Run `pos-port-knock serve --config config.toml` as root. Startup checks that
   the expiry LaunchDaemon is loaded before it installs PF rules.

PF tables do not have nftables-style per-entry expiry. The expiry job runs `pos-port-knock
expire` every five seconds. When the daemon is running, the daemon holds the state lock
and does its own reconciliation.

If the daemon crashes, the launchd job obtains the lock and removes expired table entries.
Do not enable PF protection without the expiry job.

A firewall mutation can fail if PF is disabled, the anchor is not linked from the active
ruleset, or the process lacks administrator privileges.

PF connection states can outlive a lease. Expiry removes the source from the
owned table and blocks new flows under the guard rules. Existing states may
remain until PF expires them.

## Authorization flow

The client sends a single authorization packet over UDP using a shared HMAC secret. The
authenticator covers the version, credential ID, service ID, issue time, nonce, and
claimed client source IP.

The server checks the claimed address against the observed source, credential and source
policy, freshness, and durable nonce replay state before installing a lease. After the
firewall accepts the lease, the daemon returns a small response containing the request
nonce.

The client waits up to five seconds for this matching readiness response before reporting
success, so a following TCP connection or UDP datagram does not race lease installation.
The response only confirms readiness. It does not grant access.

If the response is lost, the command reports that the lease may still be active. After
success, connect to the protected service within the configured lease duration.

The client needs its public egress IP for the source claim. This is explicit so
the daemon does not depend on an external IP-discovery service. Clients behind
dynamic NAT must refresh that value when their egress address changes.

### SPA v1 packet encoding

The datagram is the following concatenation, with no padding:

| Field | Encoding |
|---|---|
| Magic | Four bytes: ASCII `POSK` |
| Version | One byte: `0x01` |
| Credential ID length | One unsigned byte, 1-48 |
| Service ID length | One unsigned byte, 1-48 |
| Issue time | Unsigned 64-bit Unix seconds, big-endian |
| Nonce | 16 cryptographically random bytes |
| Address family | One byte: `0x04` or `0x06` |
| Source address | 4 or 16 network-order address bytes |
| Credential ID | ASCII identifier bytes |
| Service ID | ASCII identifier bytes |
| Authenticator | 32-byte HMAC-SHA-256 over every preceding byte |

HMAC reference vector: key `42` repeated 32 times. Credential `laptop`. Service
`ssh`. Issue time `1800000000`. Nonce `a5` repeated 16 times. Source
`203.0.113.8`:

```text
504f534b010603000000006b49d200a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a504cb0071086c6170746f70737368c7f3c346f60177f1249c3db0c724567e00d426677bef1b7e82b11242bfde403a
```

Ordered port sequences are described in the architecture spec, but are not
enabled in this initial implementation. They require a separate bounded packet
observer and platform-specific verification.

## Operational commands

```sh
pos-port-knock serve --config /etc/product-os-port-knock/config.toml
pos-port-knock knock --server 192.0.2.1:40500 --credential laptop \
  --service ssh --key laptop.key --source-ip 203.0.113.8
pos-port-knock revoke --config /etc/product-os-port-knock/config.toml \
  --credential laptop
```

Revocation while the daemon is active is intentionally not exposed through the
public UDP endpoint. Stop the daemon, disable the credential in configuration,
run `revoke`, then restart the daemon. Keep a trusted console or other recovery
path before enabling guards on remote administration ports.

## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
