use std::{
    collections::BTreeMap, fs, path::PathBuf, time::Duration, time::SystemTime, time::UNIX_EPOCH,
};

use futures_util::TryStreamExt;
use product_os_messaging::mailbox::{
    MailboxConfig, MailboxError, MailboxService, NewOutboundMessage, NewRoute, RecipientStatus,
};
use uuid::Uuid;

struct TestMailbox {
    root: PathBuf,
    service: MailboxService,
}

impl TestMailbox {
    fn open() -> Self {
        Self::open_with_retention(30 * 24 * 60 * 60)
    }

    fn open_with_retention(default_retention_seconds: i64) -> Self {
        Self::open_with_daily_limit(default_retention_seconds, 10)
    }

    fn open_with_daily_limit(default_retention_seconds: i64, daily_limit: u64) -> Self {
        Self::open_with_limits(
            default_retention_seconds,
            daily_limit,
            1024 * 1024,
            512 * 1024,
        )
    }

    fn open_with_storage_limits(global_limit: u64, route_limit: u64) -> Self {
        Self::open_with_limits(30 * 24 * 60 * 60, 10, global_limit, route_limit)
    }

    fn open_with_limits(
        default_retention_seconds: i64,
        daily_limit: u64,
        global_limit: u64,
        route_limit: u64,
    ) -> Self {
        let root = std::env::temp_dir().join(format!("product-os-mailbox-{}", Uuid::new_v4()));
        let config = MailboxConfig {
            database_path: root.join("mailbox.sqlite3"),
            blob_directory: root.join("blobs"),
            bind_address: "127.0.0.1:0".parse().unwrap(),
            health_bind_address: "127.0.0.1:0".parse().unwrap(),
            policy_bind_address: "127.0.0.1:0".parse().unwrap(),
            tls_certificate_path: root.join("tls.crt"),
            tls_private_key_path: root.join("tls.key"),
            webhook_signing_key_path: root.join("webhook.pk8"),
            webhook_allowed_hosts: Vec::new(),
            consumer_tokens: BTreeMap::new(),
            default_retention_seconds,
            maximum_message_bytes: 64 * 1024,
            maximum_attachment_bytes: 16 * 1024,
            maximum_storage_bytes: global_limit,
            maximum_route_storage_bytes: route_limit,
            maximum_route_messages_per_day: daily_limit,
            cursor_ttl_seconds: 30,
        };
        let service = MailboxService::open(config).unwrap();
        Self { root, service }
    }

    fn create_route(&self, address: &str, aliases: &[String], retention: Option<i64>) -> String {
        self.service
            .repository
            .create_route(NewRoute {
                consumer_id: "test-consumer".to_owned(),
                application_id: "test-app".to_owned(),
                event_id: Some("test-event".to_owned()),
                address: address.to_owned(),
                aliases: aliases.to_vec(),
                retention_seconds: retention,
                webhook_url: None,
            })
            .unwrap()
            .id
    }
}

impl Drop for TestMailbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

const MULTIPART_MESSAGE: &[u8] = b"From: sender@example.test\r\n\
To: inbox@example.test\r\n\
Subject: Invitation\r\n\
Message-ID: <incoming-1@example.test>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=mailbox-boundary\r\n\
\r\n\
--mailbox-boundary\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
\r\n\
Invitation details\r\n\
--mailbox-boundary\r\n\
Content-Type: text/plain; name=\"Invite.txt\"\r\n\
Content-Disposition: attachment; filename=\"Invite.txt\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
aW52aXRl\r\n\
--mailbox-boundary--\r\n";

const SMALL_MESSAGE: &[u8] =
    b"From: s@example.test\r\nTo: inbox@example.test\r\nSubject: x\r\n\r\nx\r\n";

fn outbound_request(route_id: &str) -> NewOutboundMessage {
    NewOutboundMessage {
        consumer_id: "test-consumer".to_owned(),
        route_id: route_id.to_owned(),
        idempotency_key: "send-1".to_owned(),
        request_hash: "stable-request-fingerprint".to_owned(),
        from_address: "inbox@example.test".to_owned(),
        recipients: vec!["guest@example.test".to_owned()],
        reply_to: None,
        subject: "Invitation".to_owned(),
        message_id_header: "<outgoing-1@example.test>".to_owned(),
        in_reply_to: Some("<incoming-1@example.test>".to_owned()),
        references: vec!["<incoming-1@example.test>".to_owned()],
        text_body: "Invitation details".to_owned(),
        html_body: None,
        raw_message: b"Subject: Invitation\r\n\r\nInvitation details\r\n".to_vec(),
        attachments: Vec::new(),
    }
}

#[test]
fn plus_addressing_and_recipient_policy_follow_route_quotas() {
    let mailbox = TestMailbox::open();
    let route_id = mailbox.create_route("inbox@example.test", &[], None);

    assert_eq!(
        mailbox
            .service
            .repository
            .recipient_status("inbox+thread-1@example.test")
            .unwrap(),
        RecipientStatus::Accept
    );
    let first = mailbox
        .service
        .repository
        .ingest("inbox+thread-1@example.test", MULTIPART_MESSAGE)
        .unwrap();
    assert_eq!(first.route_id, route_id);
    assert_eq!(
        mailbox
            .service
            .repository
            .recipient_status("inbox+thread-2@example.test")
            .unwrap(),
        RecipientStatus::Accept
    );
    assert_eq!(
        mailbox
            .service
            .repository
            .recipient_status("not-a-mailbox")
            .unwrap(),
        RecipientStatus::Reject
    );
}

#[test]
fn recipient_policy_defers_routes_that_reach_the_daily_limit() {
    let mailbox = TestMailbox::open_with_daily_limit(30 * 24 * 60 * 60, 1);
    mailbox.create_route("inbox@example.test", &[], None);
    mailbox
        .service
        .repository
        .ingest("inbox+first@example.test", MULTIPART_MESSAGE)
        .unwrap();

    assert_eq!(
        mailbox
            .service
            .repository
            .recipient_status("inbox+second@example.test")
            .unwrap(),
        RecipientStatus::Defer
    );
}

#[test]
fn global_and_route_storage_quotas_reject_oversized_ingress() {
    let globally_limited = TestMailbox::open_with_storage_limits(70, 1024);
    globally_limited.create_route("inbox@example.test", &[], None);
    globally_limited
        .service
        .repository
        .ingest("inbox+first@example.test", SMALL_MESSAGE)
        .unwrap();
    assert!(matches!(
        globally_limited
            .service
            .repository
            .ingest("inbox+second@example.test", SMALL_MESSAGE),
        Err(MailboxError::CapacityExceeded)
    ));

    let route_limited = TestMailbox::open_with_storage_limits(1024, 70);
    route_limited.create_route("inbox@example.test", &[], None);
    route_limited
        .service
        .repository
        .ingest("inbox+first@example.test", SMALL_MESSAGE)
        .unwrap();
    assert!(matches!(
        route_limited
            .service
            .repository
            .ingest("inbox+second@example.test", SMALL_MESSAGE),
        Err(MailboxError::CapacityExceeded)
    ));
}

#[tokio::test]
async fn ingest_is_deduplicated_and_attachments_stream_from_storage() {
    let mailbox = TestMailbox::open();
    mailbox.create_route("inbox@example.test", &[], None);

    let first = mailbox
        .service
        .repository
        .ingest("inbox+event@example.test", MULTIPART_MESSAGE)
        .unwrap();
    let replay = mailbox
        .service
        .repository
        .ingest("inbox+event@example.test", MULTIPART_MESSAGE)
        .unwrap();
    assert_eq!(replay.id, first.id);
    assert_eq!(first.recipient, "inbox+event@example.test");

    let message = mailbox
        .service
        .repository
        .get_message("test-consumer", &first.id)
        .unwrap();
    assert_eq!(message.summary.subject.as_deref(), Some("Invitation"));
    assert_eq!(message.text_body.trim(), "Invitation details");
    assert_eq!(message.summary.attachments[0].filename, "Invite.txt");
    assert_eq!(
        mailbox
            .service
            .repository
            .read_raw("test-consumer", &first.id)
            .unwrap(),
        MULTIPART_MESSAGE
    );

    let (_, stream) = mailbox
        .service
        .repository
        .read_attachment(
            "test-consumer",
            &first.id,
            &message.summary.attachments[0].id,
        )
        .unwrap();
    let bytes = stream
        .try_fold(Vec::new(), |mut contents, chunk| async move {
            contents.extend_from_slice(&chunk);
            Ok(contents)
        })
        .await
        .unwrap();
    assert_eq!(bytes, b"invite");
    assert!(matches!(
        mailbox
            .service
            .repository
            .get_message("another-consumer", &first.id),
        Err(MailboxError::NotFound)
    ));
}

#[test]
fn route_message_pages_filter_dates_and_bind_cursors_to_route() {
    let mailbox = TestMailbox::open();
    let route_id = mailbox.create_route("inbox@example.test", &[], None);
    let other_route_id = mailbox.create_route("other@example.test", &[], None);
    mailbox
        .service
        .repository
        .ingest("inbox+first@example.test", MULTIPART_MESSAGE)
        .unwrap();
    mailbox
        .service
        .repository
        .ingest("inbox+second@example.test", MULTIPART_MESSAGE)
        .unwrap();
    mailbox
        .service
        .repository
        .ingest("other@example.test", MULTIPART_MESSAGE)
        .unwrap();

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let from = now - 60;
    let to = now + 60;
    let first_page = mailbox
        .service
        .repository
        .list_messages("test-consumer", &route_id, from, to, None, 1)
        .unwrap();
    assert_eq!(first_page.messages.len(), 1);
    assert!(first_page.has_more);
    let cursor = first_page.next_cursor.unwrap();
    let first_id = first_page.messages[0].id.clone();

    let second_page = mailbox
        .service
        .repository
        .list_messages("test-consumer", &route_id, from, to, Some(&cursor), 1)
        .unwrap();
    assert_eq!(second_page.messages.len(), 1);
    assert!(!second_page.has_more);
    assert_ne!(second_page.messages[0].id, first_id);
    assert!(second_page.next_cursor.is_none());

    let empty_range = mailbox
        .service
        .repository
        .list_messages("test-consumer", &route_id, from - 60, from, None, 10)
        .unwrap();
    assert!(empty_range.messages.is_empty());

    assert!(matches!(
        mailbox.service.repository.list_messages(
            "test-consumer",
            &other_route_id,
            from,
            to,
            Some(&cursor),
            1,
        ),
        Err(MailboxError::InvalidRequest)
    ));
}

#[test]
fn outbound_idempotency_and_change_cursors_are_stable() {
    let mailbox = TestMailbox::open();
    let route_id = mailbox.create_route("inbox@example.test", &[], None);
    let request = outbound_request(&route_id);

    let (first, created) = mailbox
        .service
        .repository
        .queue_outbound(request.clone())
        .unwrap();
    assert!(created);
    assert_eq!(first.state, "pending");

    let (replay, created) = mailbox
        .service
        .repository
        .queue_outbound(request.clone())
        .unwrap();
    assert!(!created);
    assert_eq!(replay.id, first.id);

    let mut conflicting_request = request;
    conflicting_request.request_hash = "different-fingerprint".to_owned();
    assert!(matches!(
        mailbox
            .service
            .repository
            .queue_outbound(conflicting_request),
        Err(MailboxError::Conflict)
    ));

    let page = mailbox
        .service
        .repository
        .list_changes("test-consumer", None, 1)
        .unwrap();
    assert_eq!(page.changes.len(), 1);
    assert!(!page.has_more);
    let acknowledged = mailbox
        .service
        .repository
        .acknowledge_cursor("test-consumer", &page.next_cursor)
        .unwrap();
    assert_eq!(acknowledged, page.changes[0].sequence);
    mailbox
        .service
        .repository
        .set_delivery_state("test-consumer", &first.id, "delivered")
        .unwrap();
    let next = mailbox
        .service
        .repository
        .list_changes("test-consumer", Some(&page.next_cursor), 1)
        .unwrap();
    assert_eq!(next.changes.len(), 1);
    assert_eq!(next.changes[0].state, "delivered");
}

#[test]
fn webhook_outbox_contains_only_content_free_hints_and_retries_with_backoff() {
    let mailbox = TestMailbox::open();
    mailbox
        .service
        .repository
        .create_route(NewRoute {
            consumer_id: "test-consumer".to_owned(),
            application_id: "test-app".to_owned(),
            event_id: None,
            address: "inbox@example.test".to_owned(),
            aliases: Vec::new(),
            retention_seconds: None,
            webhook_url: Some("https://hooks.example.test/mailbox".to_owned()),
        })
        .unwrap();
    let message = mailbox
        .service
        .repository
        .ingest("inbox@example.test", MULTIPART_MESSAGE)
        .unwrap();
    let webhook = mailbox.service.repository.claim_webhook().unwrap().unwrap();
    assert!(webhook.payload.contains(&message.id));
    assert!(!webhook.payload.contains("Invitation details"));
    assert!(!webhook.payload.contains("aW52aXRl"));

    mailbox
        .service
        .repository
        .finish_webhook(&webhook, false)
        .unwrap();
    assert!(mailbox
        .service
        .repository
        .claim_webhook()
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn retention_expires_payloads_and_preserves_message_metadata() {
    let mailbox = TestMailbox::open_with_retention(1);
    mailbox.create_route("inbox@example.test", &[], Some(1));
    let message = mailbox
        .service
        .repository
        .ingest("inbox@example.test", MULTIPART_MESSAGE)
        .unwrap();

    tokio::time::sleep(Duration::from_millis(1_100)).await;
    assert_eq!(mailbox.service.repository.cleanup_expired().unwrap(), 1);

    let retained = mailbox
        .service
        .repository
        .get_message("test-consumer", &message.id)
        .unwrap();
    assert!(retained.summary.body_expired);
    assert!(retained.text_body.is_empty());
    assert!(matches!(
        mailbox
            .service
            .repository
            .read_raw("test-consumer", &message.id),
        Err(MailboxError::PayloadExpired)
    ));
}

#[test]
fn route_and_alias_addresses_cannot_collide() {
    let mailbox = TestMailbox::open();
    mailbox.create_route("inbox@example.test", &[], None);
    assert!(matches!(
        mailbox.service.repository.create_route(NewRoute {
            consumer_id: "test-consumer".to_owned(),
            application_id: "test-app".to_owned(),
            event_id: None,
            address: "other@example.test".to_owned(),
            aliases: vec!["inbox@example.test".to_owned()],
            retention_seconds: None,
            webhook_url: None,
        }),
        Err(MailboxError::Conflict)
    ));
}

#[test]
fn route_export_is_owner_scoped_and_keyset_paginated() {
    let mailbox = TestMailbox::open();
    mailbox.create_route("inbox-a@example.test", &[], None);
    mailbox.create_route("inbox-b@example.test", &[], None);

    let first = mailbox
        .service
        .repository
        .list_routes("test-consumer", None, 1)
        .unwrap();
    assert_eq!(first.routes.len(), 1);
    assert!(first.has_more);
    let second = mailbox
        .service
        .repository
        .list_routes("test-consumer", first.next_after.as_deref(), 1)
        .unwrap();
    assert_eq!(second.routes.len(), 1);
    assert!(!second.has_more);
    assert_ne!(first.routes[0].id, second.routes[0].id);
    assert!(mailbox
        .service
        .repository
        .list_routes("another-consumer", None, 100)
        .unwrap()
        .routes
        .is_empty());
}
