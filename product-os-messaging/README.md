# Product OS : Messaging

[![Crates.io](https://img.shields.io/crates/v/product-os-messaging)](https://crates.io/crates/product-os-messaging)
[![Documentation](https://docs.rs/product-os-messaging/badge.svg)](https://docs.rs/product-os-messaging)
[![Rust 1.81+](https://img.shields.io/badge/rust-1.81%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-messaging)

Product OS : Messaging provides provider-independent outbound message content
and delivery interfaces for SMTP email and WhatsApp Business Platform Cloud API
messages.

## Feature Flags

The crate has no feature flags. The SMTP provider is available by default.

## Installation

```toml
[dependencies]
product-os-messaging = "0.1.2"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Pin the version to match the crate `Cargo.toml` when using path or git
dependencies.

## Documentation

Full API documentation is available at
[docs.rs/product-os-messaging](https://docs.rs/product-os-messaging).

## Usage

Applications construct provider-independent `OutboundMessage` values and send
them through an injected `OutboundProvider`. Authentication can create
sign-in email content without knowing how the provider delivers it. WhatsApp
text and approved template messages use the same provider interface.

```rust,no_run
use product_os_messaging::{EmailMessage, OutboundMessage, OutboundProvider, SmtpEmailProvider};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let provider = SmtpEmailProvider::from_env()?;
    let email = EmailMessage::text(
        "user@example.com",
        "Your sign-in code",
        "Use code 123456 to sign in.",
    );
    let receipt = provider.send(OutboundMessage::Email(email)).await?;
    println!("Accepted by {}", receipt.provider);
    Ok(())
}
```

## SMTP Configuration

`SmtpEmailProvider::from_env` reads `SMTP_HOST`, `SMTP_FROM_EMAIL` (or
`SMTP_FROM`), `SMTP_USERNAME` (or `SMTP_USER`), and `SMTP_APP_PASSWORD` (or
`SMTP_PASS`). `SMTP_PORT` defaults to 587, and `SMTP_SECURITY` defaults to
`starttls`. `SMTP_FROM_NAME` is optional.

STARTTLS is required for remote SMTP delivery. The explicitly selected
`loopback` mode omits credentials and accepts only `localhost` or a loopback
IP address. Configuration and delivery errors do not include SMTP credentials
or message contents.

## WhatsApp Cloud API

`WhatsAppCloudApiProvider::from_env` reads the access token, phone-number ID,
and explicit Graph API version from `WHATSAPP_CLOUD_API_ACCESS_TOKEN`,
`WHATSAPP_CLOUD_API_PHONE_NUMBER_ID`, and
`WHATSAPP_CLOUD_API_GRAPH_API_VERSION`. The optional
`WHATSAPP_CLOUD_API_TIMEOUT_SECONDS` defaults to 30 seconds and is limited to
120 seconds. Configuration debug output redacts the token and phone-number ID.

```rust,no_run
use product_os_messaging::{
    OutboundMessage, OutboundProvider, WhatsAppCloudApiProvider, WhatsAppMessage,
    WhatsAppTextMessage,
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let provider = WhatsAppCloudApiProvider::from_env()?;
    let message = WhatsAppMessage::Text(WhatsAppTextMessage::new(
        "+14155552671",
        "Your appointment is tomorrow.",
    ));
    let receipt = provider.send(OutboundMessage::WhatsApp(message)).await?;
    println!("Accepted by {}", receipt.provider);
    Ok(())
}
```

Templates support header/body text parameters and quick-reply button payloads.
`DeliveryReceipt::provider_message_id` contains Meta's opaque message ID when
the API accepts a send. A timed-out or otherwise ambiguous request returns
`MessagingError::DeliveryOutcomeUnknown`; the provider does not retry it.

`parse_webhook_payload` extracts inbound text and sent/delivered/read/failed
status values from batched webhook JSON. `verify_webhook_signature` checks the
`X-Hub-Signature-256` header against the exact raw body and a borrowed Meta App
Secret. The secret is not stored by this crate. Webhook hosting, account and
phone-number checks, persistence, and replay-safe processing belong to the
consumer. The provider uses the repository's restricted quantum TLS
profile and does not enable a classical fallback. The remote Graph API endpoint
must support that profile for the TLS connection to succeed.

Adding the WhatsApp message variant and receipt ID is a public API change;
this release is versioned `0.1.0` under the crate's pre-1.0 policy.

## API Mailbox

The crate also builds an API-only mailbox service and a restricted local-delivery
command. The mailbox is a temporary replay buffer for trusted server-side
consumers; consuming applications remain responsible for their durable message
history. It does not provide IMAP or POP.

Build the service binaries for the target host with Cargo's release profile:

```bash
cargo build --release --bin mailboxd --bin mailbox-ingest
```

The service exposes a versioned JSON API at `/v1`. It supports route creation,
alias registration and disablement, idempotent outbound sends, ordered change
pages, message and attachment retrieval, delivery-state updates, and cursor
acknowledgements. `GET /healthz` reports database writes, storage availability,
worker liveness, queue depth, and unacknowledged messages nearing expiry without
returning message content or secrets.

Configure `MAILBOX_*` values in root-owned host configuration. A minimal
non-secret example is:

```text
# Replace with the Pi's reserved LAN address; forward public TCP 9445 to it.
MAILBOX_BIND=<PI_LAN_IP>:9445
MAILBOX_POLICY_BIND=127.0.0.1:10040
MAILBOX_DATABASE_PATH=/var/lib/product-os-messaging/mailbox.sqlite3
MAILBOX_BLOB_DIRECTORY=/var/lib/product-os-messaging/blobs
MAILBOX_TLS_CERTIFICATE=/etc/product-os-messaging/tls/mailbox-chain.pem
MAILBOX_TLS_PRIVATE_KEY=/etc/product-os-messaging/tls/mailbox-key.pem
MAILBOX_WEBHOOK_SIGNING_KEY=/etc/product-os-messaging/keys/webhook-ml-dsa-65.pk8
MAILBOX_WEBHOOK_ALLOWED_HOSTS=api.example.com
MAILBOX_CONSUMERS={"wedding-planner":["replace-with-a-random-token-of-at-least-32-characters"]}
MAILBOX_RETENTION_SECONDS=2592000
MAILBOX_MAX_MESSAGE_BYTES=26214400
MAILBOX_MAX_ATTACHMENT_BYTES=10485760
MAILBOX_MAX_STORAGE_BYTES=2147483648
MAILBOX_MAX_ROUTE_STORAGE_BYTES=536870912
MAILBOX_MAX_ROUTE_MESSAGES_PER_DAY=500
MAILBOX_CURSOR_TTL_SECONDS=2592000

# Submit mailbox sends to the local Postfix instance.
SMTP_HOST=127.0.0.1
SMTP_PORT=25
SMTP_SECURITY=loopback
SMTP_FROM_EMAIL=mailbox@example.com
```

The API listener defaults to TLS 1.3 with X25519MLKEM768 and ML-DSA-65.
The `mailbox-public-acme` Cargo feature and `MAILBOX_TLS_MODE=public-acme`
explicitly select a P-256 certificate for the Shindig mailbox. This mode keeps
TLS 1.3 and hybrid key exchange. It has no automatic retry or plaintext fallback.
The Pi profile manages the public certificate with Certbot and a dedicated
renewal timer. Verify the consumer's TLS handshake and limit firewall access
to the approved API ingress before public exposure.

`MAILBOX_CONSUMERS` maps each consumer ID to one or more bearer tokens so tokens
can rotate. API requests use `Authorization: Bearer …`; access is scoped to
routes owned by that consumer. Route creation, outbound sends, and attachment
downloads are rate-limited. Raw MIME and attachment downloads use the same
ownership checks as message retrieval.

### Initial v1 contracts

Register an active route with `POST /v1/routes`:

```json
{
  "application_id": "wedding-planner",
  "event_id": "event-123",
  "address": "team@example.test",
  "aliases": [],
  "retention_seconds": 2592000,
  "webhook_url": "https://api.example.com/mailbox-hints"
}
```

The service normalizes addresses for matching and preserves original message
headers for display. Plus-addresses such as `team+thread1@example.test`
resolve to `team@example.test` when the base address is an active route;
an explicitly registered plus-address alias takes precedence. A route owner
can enumerate its routes with `GET /v1/routes?limit=50`; continue a bounded
page with `after=<last route id>`. A route owner can update retention or the webhook URL with
`PATCH /v1/routes/{route_id}`, disable the route with
`POST /v1/routes/{route_id}/disable`, add a plus-address or other exact alias
with `POST /v1/routes/{route_id}/aliases`, and remove an alias with
`DELETE /v1/routes/{route_id}/aliases/{address}`. Disabled routes fail the
Postfix recipient policy check. Address tags identify routes or threads; they
do not grant authorization.

List messages for one owned route within a received-time range with
`GET /v1/routes/{route_id}/messages?from=<unix-seconds>&to=<unix-seconds>&limit=50`.
Both timestamps are required UTC Unix seconds; `from` is inclusive and `to` is
exclusive. Results are ordered newest first and contain message summaries with
IDs that can be passed to `GET /v1/messages/{id}` for full bodies and headers.
The default page size is 50 and the maximum is 100. When `has_more` is true,
pass the returned opaque `next_cursor` as `cursor` with the same route and time
range. Message-list cursors expire after `MAILBOX_CURSOR_TTL_SECONDS`.

Send email with `POST /v1/outbound` and a required `Idempotency-Key` header.
The JSON body includes `route_id`, `recipients`, `subject`, `text_body`, and
optional `from_address`, `from_name`, `reply_to`, `in_reply_to`, `references`,
`html_body`, and base64 encoded `attachments` (`filename`, `content_type`, and
`data_base64`). The route address is the only permitted sender; `reply_to` must
be that route or one of its registered aliases. A new request returns HTTP 202
with a durable opaque message ID and `pending` state. A same-key, same-body
retry returns the same message; reusing a key with a different body returns
HTTP 409. The worker submits through local Postfix with retry backoff. `queued`
means accepted by Postfix; later `delivered`, `deferred`, or `failed` states can
be reported with `POST /v1/outbound/{message_id}/delivery`.

Changes default to 50 per page and are capped at 100. Retrieve message bodies
with `GET /v1/messages/{id}`, original RFC 822 bytes with
`GET /v1/messages/{id}/raw`, and attachments with
`GET /v1/messages/{id}/attachments/{attachment_id}`. Each message summary
includes the envelope `recipient`, which lets the consumer resolve a registered
thread alias. Attachment downloads stream from the blob store and return an
explicit `Content-Disposition: attachment`. Expired bodies and attachments return HTTP 410 while their
metadata remains visible. General request errors use an `error` object with a
stable code such as `invalid_request`, `unauthorized`, `not_found`, `conflict`,
`cursor_expired`, `message_expired`, `capacity_exceeded`, or
`message_too_large`, or `mailbox_unavailable`.

Default limits are 25 MiB per message, 10 MiB per attachment, 2 GiB of blob
storage, 512 MiB per route, and 500 messages per route per day. Override them
with the corresponding `MAILBOX_MAX_*` settings. New messages inherit the
route's retention setting, defaulting to 30 days.

### Postfix local handoff

Use Postfix for Internet SMTP, durable queueing, and outbound delivery. Its
recipient policy listener binds only to loopback and rejects inactive or
unknown mailbox routes during `RCPT TO`, and temporarily defers recipients that
have reached route or global quotas. Keep `reject_unauth_destination`
before the policy check so a policy `OK` cannot permit relay:

```text
# main.cf; retain the host's existing transport and submission settings.
virtual_mailbox_domains = wedding.shindigplanner.com
message_size_limit = 26214400
maximal_queue_lifetime = 5d
bounce_queue_lifetime = 5d
smtpd_recipient_restrictions =
    reject_unauth_destination,
    check_policy_service inet:127.0.0.1:10040
virtual_transport = mailbox-delivery
```

```text
# master.cf
mailbox-delivery unix - n n - - pipe
  flags=Rq user=product-os-messaging argv=/usr/bin/env MAILBOX_DATABASE_PATH=/var/lib/product-os-messaging/mailbox.sqlite3 MAILBOX_BLOB_DIRECTORY=/var/lib/product-os-messaging/blobs MAILBOX_RETENTION_SECONDS=2592000 MAILBOX_MAX_MESSAGE_BYTES=26214400 MAILBOX_MAX_ATTACHMENT_BYTES=10485760 MAILBOX_MAX_STORAGE_BYTES=2147483648 MAILBOX_MAX_ROUTE_STORAGE_BYTES=536870912 MAILBOX_MAX_ROUTE_MESSAGES_PER_DAY=500 /usr/bin/mailbox-ingest --recipient=${recipient}
```

The pipe command reads RFC 822 bytes from standard input and exits successfully
only after the message and its blobs commit to SQLite/filesystem storage. It
returns a temporary failure for storage errors so Postfix retries and a
permanent failure for invalid, oversized, or no-longer-active recipients. The API
delivery process receives only storage paths and quota settings; it does not
need API bearer tokens, TLS private keys, or webhook signing keys. Keep these
non-secret values identical to the service storage settings. The API
service owns neither Postfix configuration nor its restart lifecycle; the
existing host-MTA deployment remains that owner. Continue to use the existing
authenticated TCP 587 notification submission during mailbox introduction.

### Synchronization, webhooks, and retention

Call `GET /v1/changes?cursor=<token>&limit=50` to page inbound messages and
delivery-state changes. An empty cursor starts at sequence zero. Each response
returns an opaque `next_cursor` and `has_more`; a cursor expires after the
configured cursor TTL and returns HTTP 410 with `cursor_expired`. Persist all
changes idempotently in the application database, then call
`POST /v1/cursors/ack` with that cursor. Replaying an earlier cursor is safe.

Webhook requests are signed hints and never contain body or attachment content.
The service signs `timestamp.delivery_id.raw_json_body` with an ML-DSA-65
private key stored as PKCS#8 DER. Headers are `X-Mailbox-Delivery-Id`,
`X-Mailbox-Timestamp`, and `X-Mailbox-Signature: v1=<base64-signature>`. Verify
the timestamp freshness and signature with the matching Product OS security
public key, deduplicate delivery IDs, and reconcile through the changes API.
Webhook URLs must use HTTPS on port 443 and exactly match an entry in
`MAILBOX_WEBHOOK_ALLOWED_HOSTS`; redirects are disabled.

The default body and attachment retention is 30 days. Expiration removes raw
MIME and attachment blobs and clears parsed body text at the deadline while
leaving message metadata and change history available. An unacknowledged message
is not removed before its configured retention deadline. Back up the SQLite
database and blob directory as one consistent set; pause mailbox writes or use
a filesystem snapshot covering both. Restore both together and verify the
database and blob paths before restarting the service.

HTML bodies are returned as received and must be sanitized by the consuming
application before display. Attachments are explicit downloads with
`Content-Disposition: attachment`; do not render remote content automatically.

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
