#![cfg(all(feature = "analytics_outbox", feature = "postgres_relational_store"))]

use product_os_store::{
    analytics_outbox::{AnalyticsEventRecord, AnalyticsOutbox, RelationalAnalyticsOutbox},
    ProductOSRelationalStore, RelationalKind, RelationalStore,
};
use std::sync::Arc;
use uuid::Uuid;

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

#[tokio::test]
async fn postgres_outbox_conforms_for_delivery_concurrency_retention_and_transactions() {
    let Ok(connection_url) = std::env::var("PRODUCT_OS_TEST_ANALYTICS_POSTGRES_URL") else {
        eprintln!("skipping Postgres outbox conformance: test URL is not configured");
        return;
    };
    let config = RelationalStore {
        enabled: true,
        kind: RelationalKind::Postgres,
        host: String::new(),
        port: 0,
        secure: true,
        db_name: String::new(),
        username: None,
        password: None,
        pool_size: 4,
        default_limit: 100,
        default_offset: 0,
        prefix: None,
        connection_url: Some(connection_url),
    };
    let mut store = ProductOSRelationalStore::try_new(&config).unwrap();
    store.connect().await.unwrap();
    let store = Arc::new(store);
    let outbox = RelationalAnalyticsOutbox::new(store.clone());
    outbox.initialize().await.unwrap();

    let client_key = format!("analytics_rate_test_{}", Uuid::new_v4().simple());
    assert_eq!(
        outbox
            .record_ingress_attempt(&client_key, 1_700_000_000, 60, 2)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        outbox
            .record_ingress_attempt(&client_key, 1_700_000_001, 60, 2)
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        outbox
            .record_ingress_attempt(&client_key, 1_700_000_002, 60, 2)
            .await
            .unwrap(),
        3
    );
    assert_eq!(
        outbox
            .record_ingress_attempt(&client_key, 1_700_000_060, 60, 2)
            .await
            .unwrap(),
        1
    );
    let concurrent_key = format!("analytics_rate_race_{}", Uuid::new_v4().simple());
    let concurrent_now = chrono::Utc::now().timestamp();
    let (left, right) = tokio::join!(
        outbox.record_ingress_attempt(&concurrent_key, concurrent_now, 60, 1),
        outbox.record_ingress_attempt(&concurrent_key, concurrent_now, 60, 1),
    );
    let mut concurrent_counts = [left.unwrap(), right.unwrap()];
    concurrent_counts.sort();
    assert_eq!(concurrent_counts, [1, 2]);

    let destination = format!("analytics_test_{}", Uuid::new_v4().simple());
    let now = chrono::Utc::now();
    let now_text = now.to_rfc3339();
    let future = (now + chrono::Duration::days(90)).to_rfc3339();
    let event_id = Uuid::new_v4().to_string();
    let first = event(&event_id, &now_text, &future);
    let mut duplicate = first.clone();
    duplicate.payload = "{\"different\":true}".into();
    outbox.append(&first, &[destination.clone()]).await.unwrap();
    outbox
        .append(&duplicate, &[destination.clone()])
        .await
        .unwrap();

    let first_claim = outbox
        .claim(
            &destination,
            &(now + chrono::Duration::seconds(1)).to_rfc3339(),
            &(now + chrono::Duration::seconds(61)).to_rfc3339(),
            1,
        )
        .await
        .unwrap()
        .remove(0);
    assert_eq!(first_claim.event.payload, first.payload);
    assert_eq!(first_claim.delivery.attempt_count, 1);
    assert!(outbox
        .retry(
            &event_id,
            &destination,
            first_claim.delivery.lease_token.as_deref().unwrap(),
            &(now + chrono::Duration::seconds(30)).to_rfc3339(),
            "transient",
        )
        .await
        .unwrap());
    let retry_claim = outbox
        .claim(
            &destination,
            &(now + chrono::Duration::seconds(31)).to_rfc3339(),
            &(now + chrono::Duration::seconds(91)).to_rfc3339(),
            1,
        )
        .await
        .unwrap()
        .remove(0);
    assert_eq!(retry_claim.delivery.attempt_count, 2);
    assert!(outbox
        .dead_letter(
            &event_id,
            &destination,
            retry_claim.delivery.lease_token.as_deref().unwrap(),
            "permanent",
        )
        .await
        .unwrap());
    assert_eq!(outbox.status(&destination).await.unwrap().dead_letter, 1);
    assert_eq!(
        outbox
            .replay(
                &destination,
                std::slice::from_ref(&event_id),
                &(now + chrono::Duration::seconds(100)).to_rfc3339(),
            )
            .await
            .unwrap(),
        1
    );
    let replay_claim = outbox
        .claim(
            &destination,
            &(now + chrono::Duration::seconds(101)).to_rfc3339(),
            &(now + chrono::Duration::seconds(161)).to_rfc3339(),
            1,
        )
        .await
        .unwrap()
        .remove(0);
    assert!(outbox
        .acknowledge(
            &event_id,
            &destination,
            replay_claim.delivery.lease_token.as_deref().unwrap(),
            &(now + chrono::Duration::seconds(102)).to_rfc3339(),
        )
        .await
        .unwrap());
    assert_eq!(outbox.status(&destination).await.unwrap().delivered, 1);

    let concurrent_ids = (0..10)
        .map(|_| Uuid::new_v4().to_string())
        .collect::<Vec<_>>();
    for event_id in &concurrent_ids {
        outbox
            .append(&event(event_id, &now_text, &future), &[destination.clone()])
            .await
            .unwrap();
    }
    let ready_at = (now + chrono::Duration::seconds(200)).to_rfc3339();
    let lease_until = (now + chrono::Duration::seconds(260)).to_rfc3339();
    let (left, right) = tokio::join!(
        outbox.claim(&destination, &ready_at, &lease_until, 10),
        outbox.claim(&destination, &ready_at, &lease_until, 10),
    );
    let left = left.unwrap();
    let right = right.unwrap();
    assert_eq!(left.len() + right.len(), 10);
    let mut claimed_ids = left
        .iter()
        .chain(right.iter())
        .map(|claim| claim.event.event_id.clone())
        .collect::<Vec<_>>();
    claimed_ids.sort();
    claimed_ids.dedup();
    assert_eq!(claimed_ids.len(), 10);

    let table = format!("analytics_atomic_{}", Uuid::new_v4().simple());
    store
        .execute_raw(&format!(
            "CREATE TABLE {table} (record_id TEXT PRIMARY KEY NOT NULL)"
        ))
        .await
        .unwrap();
    let atomic_event_id = Uuid::new_v4().to_string();
    let application_statement = format!("INSERT INTO {table} (record_id) VALUES ('committed')");
    outbox
        .append_in_transaction(
            &[application_statement],
            &event(&atomic_event_id, &now_text, &future),
            &[destination.clone()],
        )
        .await
        .unwrap();
    let domain_row = store
        .get_one_raw(&format!(
            "SELECT record_id FROM {table} WHERE record_id = 'committed'"
        ))
        .await
        .unwrap();
    assert!(domain_row.is_some());

    let rolled_back_id = Uuid::new_v4().to_string();
    let duplicate_application_statement =
        format!("INSERT INTO {table} (record_id) VALUES ('committed')");
    assert!(outbox
        .append_in_transaction(
            &[duplicate_application_statement],
            &event(&rolled_back_id, &now_text, &future),
            &[destination.clone()],
        )
        .await
        .is_err());
    assert!(store
        .get_one_raw(&format!(
            "SELECT event_id FROM analytics_events WHERE event_id = {}",
            format!("'{}'", rolled_back_id)
        ))
        .await
        .unwrap()
        .is_none());

    let expired_id = Uuid::new_v4().to_string();
    outbox
        .append(
            &event(
                &expired_id,
                &now_text,
                &(now - chrono::Duration::seconds(1)).to_rfc3339(),
            ),
            &[destination.clone()],
        )
        .await
        .unwrap();
    let purge_at = (now + chrono::Duration::seconds(1)).to_rfc3339();
    assert!(outbox.purge_expired(&purge_at, 100).await.unwrap() >= 1);

    let cleanup_ids = concurrent_ids
        .into_iter()
        .chain([event_id, atomic_event_id, expired_id])
        .map(|id| format!("'{}'", id.replace('\'', "''")))
        .collect::<Vec<_>>()
        .join(", ");
    store
        .execute_raw(&format!(
            "DELETE FROM analytics_deliveries WHERE event_id IN ({cleanup_ids})"
        ))
        .await
        .unwrap();
    store
        .execute_raw(&format!(
            "DELETE FROM analytics_events WHERE event_id IN ({cleanup_ids})"
        ))
        .await
        .unwrap();
    store
        .execute_raw(&format!("DROP TABLE {table}"))
        .await
        .unwrap();
}
