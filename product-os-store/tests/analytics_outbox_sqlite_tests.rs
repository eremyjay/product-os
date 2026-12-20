#![cfg(all(feature = "analytics_outbox", feature = "sqlite_relational_store"))]

use product_os_store::{
    analytics_outbox::{AnalyticsEventRecord, AnalyticsOutbox, RelationalAnalyticsOutbox},
    ProductOSRelationalStore, RelationalKind, RelationalStore,
};
use std::sync::Arc;

fn event(event_id: &str, received_at: &str, retention_until: &str) -> AnalyticsEventRecord {
    AnalyticsEventRecord {
        event_id: event_id.into(),
        event_name: "page_viewed".into(),
        schema_version: 1,
        occurred_at: received_at.into(),
        received_at: received_at.into(),
        source: "web".into(),
        payload: "{\"safe\":true}".into(),
        retention_until: Some(retention_until.into()),
    }
}

async fn sqlite_outbox() -> (
    tempfile::NamedTempFile,
    Arc<ProductOSRelationalStore>,
    RelationalAnalyticsOutbox,
) {
    let database = tempfile::NamedTempFile::new().unwrap();
    let config = RelationalStore {
        enabled: true,
        kind: RelationalKind::Sqlite,
        host: String::new(),
        port: 0,
        secure: false,
        db_name: database.path().to_string_lossy().into_owned(),
        username: None,
        password: None,
        pool_size: 1,
        default_limit: 100,
        default_offset: 0,
        prefix: None,
        connection_url: None,
    };
    let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
    store.connect().await.unwrap();
    let store = Arc::new(store);
    let outbox = RelationalAnalyticsOutbox::new(store.clone());
    (database, store, outbox)
}

#[tokio::test]
async fn sqlite_outbox_is_idempotent_and_preserves_the_first_event() {
    let (_database, _store, outbox) = sqlite_outbox().await;
    outbox.initialize().await.unwrap();
    outbox.initialize().await.unwrap();
    let first = event("event-1", "2026-01-01T00:00:00Z", "2026-04-01T00:00:00Z");
    let mut duplicate = first.clone();
    duplicate.payload = "{\"different\":true}".into();
    duplicate.received_at = "2026-01-01T00:01:00Z".into();
    let destinations = vec!["ga4".into()];

    outbox.append(&first, &destinations).await.unwrap();
    outbox.append(&duplicate, &destinations).await.unwrap();

    let claims = outbox
        .claim("ga4", "2026-01-01T00:02:00Z", "2026-01-01T00:03:00Z", 10)
        .await
        .unwrap();
    assert_eq!(claims.len(), 1);
    assert_eq!(claims[0].event.payload, first.payload);
    assert_eq!(claims[0].delivery.attempt_count, 1);
}

#[tokio::test]
async fn sqlite_ingress_rate_limit_is_shared_persistent_and_windowed() {
    let (_database, _store, outbox) = sqlite_outbox().await;
    outbox.initialize().await.unwrap();

    assert_eq!(
        outbox
            .record_ingress_attempt("client-hash", 100, 60, 2)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        outbox
            .record_ingress_attempt("client-hash", 101, 60, 2)
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        outbox
            .record_ingress_attempt("client-hash", 102, 60, 2)
            .await
            .unwrap(),
        3
    );
    assert_eq!(
        outbox
            .record_ingress_attempt("client-hash", 103, 60, 2)
            .await
            .unwrap(),
        3
    );
    assert_eq!(
        outbox
            .record_ingress_attempt("client-hash", 160, 60, 2)
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn sqlite_ingress_rate_limit_updates_atomically_across_concurrent_requests() {
    let (_database, _store, outbox) = sqlite_outbox().await;
    outbox.initialize().await.unwrap();

    let (left, right) = tokio::join!(
        outbox.record_ingress_attempt("shared-client", 1_700_000_000, 60, 1),
        outbox.record_ingress_attempt("shared-client", 1_700_000_000, 60, 1),
    );
    let mut counts = [left.unwrap(), right.unwrap()];
    counts.sort();
    assert_eq!(counts, [1, 2]);
}

#[tokio::test]
async fn sqlite_outbox_serializes_concurrent_claims_and_rejects_stale_tokens() {
    let (_database, _store, outbox) = sqlite_outbox().await;
    outbox.initialize().await.unwrap();
    for index in 0..10 {
        let event_id = format!("event-{index:02}");
        outbox
            .append(
                &event(&event_id, "2026-01-01T00:00:00Z", "2026-04-01T00:00:00Z"),
                &["ga4".into()],
            )
            .await
            .unwrap();
    }

    let (left, right) = tokio::join!(
        outbox.claim("ga4", "2026-01-01T00:01:00Z", "2026-01-01T00:02:00Z", 10,),
        outbox.claim("ga4", "2026-01-01T00:01:00Z", "2026-01-01T00:02:00Z", 10,)
    );
    let left = left.unwrap();
    let right = right.unwrap();
    let mut ids = left
        .iter()
        .chain(right.iter())
        .map(|claim| claim.event.event_id.clone())
        .collect::<Vec<_>>();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 10);
    assert_eq!(left.len() + right.len(), 10);

    let claim = left.first().or_else(|| right.first()).unwrap();
    let stale_token = claim.delivery.lease_token.as_deref().unwrap();
    let reclaimed = outbox
        .claim("ga4", "2026-01-01T00:02:01Z", "2026-01-01T00:03:00Z", 1)
        .await
        .unwrap();
    assert_eq!(reclaimed.len(), 1);
    let reclaimed = &reclaimed[0];
    assert_eq!(reclaimed.event.event_id, claim.event.event_id);
    assert!(!outbox
        .acknowledge(
            &claim.event.event_id,
            "ga4",
            stale_token,
            "2026-01-01T00:02:02Z",
        )
        .await
        .unwrap());
    assert!(outbox
        .acknowledge(
            &reclaimed.event.event_id,
            "ga4",
            reclaimed.delivery.lease_token.as_deref().unwrap(),
            "2026-01-01T00:02:02Z",
        )
        .await
        .unwrap());
}

#[tokio::test]
async fn sqlite_outbox_retries_replays_reports_and_purges() {
    let (_database, _store, outbox) = sqlite_outbox().await;
    outbox.initialize().await.unwrap();
    outbox
        .append(
            &event("event-1", "2026-01-01T00:00:00Z", "2026-01-02T00:00:00Z"),
            &["ga4".into()],
        )
        .await
        .unwrap();
    let claim = outbox
        .claim("ga4", "2026-01-01T00:01:00Z", "2026-01-01T00:02:00Z", 1)
        .await
        .unwrap()
        .remove(0);
    assert!(outbox
        .retry(
            "event-1",
            "ga4",
            claim.delivery.lease_token.as_deref().unwrap(),
            "2026-01-01T00:05:00Z",
            "transient",
        )
        .await
        .unwrap());
    let retry = outbox
        .claim("ga4", "2026-01-01T00:05:00Z", "2026-01-01T00:06:00Z", 1)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(retry.delivery.attempt_count, 2);
    assert!(outbox
        .dead_letter(
            "event-1",
            "ga4",
            retry.delivery.lease_token.as_deref().unwrap(),
            "permanent",
        )
        .await
        .unwrap());
    assert_eq!(outbox.status("ga4").await.unwrap().dead_letter, 1);
    assert_eq!(
        outbox
            .replay("ga4", &["event-1".into()], "2026-01-01T00:07:00Z")
            .await
            .unwrap(),
        1
    );
    assert_eq!(outbox.status("ga4").await.unwrap().pending, 1);
    assert_eq!(
        outbox
            .purge_expired("2026-01-03T00:00:00Z", 20)
            .await
            .unwrap(),
        1
    );
    assert_eq!(outbox.status("ga4").await.unwrap().pending, 0);
}

#[tokio::test]
async fn sqlite_outbox_commits_and_rolls_back_with_application_statements() {
    let (_database, store, outbox) = sqlite_outbox().await;
    outbox.initialize().await.unwrap();
    store
        .execute_raw("CREATE TABLE domain_records (record_id TEXT PRIMARY KEY NOT NULL)")
        .await
        .unwrap();

    let committed_statements =
        vec!["INSERT INTO domain_records (record_id) VALUES ('committed')".into()];
    outbox
        .append_in_transaction(
            &committed_statements,
            &event(
                "atomic-event",
                "2026-01-01T00:00:00Z",
                "2026-04-01T00:00:00Z",
            ),
            &["ga4".into()],
        )
        .await
        .unwrap();
    let row = store
        .get_one_raw("SELECT record_id FROM domain_records WHERE record_id = 'committed'")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.try_get::<String>("record_id").unwrap(), "committed");
    assert_eq!(outbox.status("ga4").await.unwrap().pending, 1);

    let rollback_statements =
        vec!["INSERT INTO domain_records (record_id) VALUES ('committed')".into()];
    assert!(outbox
        .append_in_transaction(
            &rollback_statements,
            &event(
                "rolled-back-event",
                "2026-01-01T00:01:00Z",
                "2026-04-01T00:00:00Z",
            ),
            &["ga4".into()],
        )
        .await
        .is_err());
    let row = store
        .get_one_raw("SELECT event_id FROM analytics_events WHERE event_id = 'rolled-back-event'")
        .await
        .unwrap();
    assert!(row.is_none());
    assert_eq!(outbox.status("ga4").await.unwrap().pending, 1);
}
