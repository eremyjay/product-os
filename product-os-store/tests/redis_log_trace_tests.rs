#![cfg(all(feature = "redis_key_value_store", feature = "redis_queue_store"))]

use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
use product_os_store::{
    KeyValueKind, KeyValueStore, ProductOSKeyValueStore, ProductOSQueueStore, QueueKind, QueueStore,
};
use std::sync::Mutex;

#[derive(Default)]
struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);

impl EventHook for Capture {
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        event.validate().unwrap();
        let fields = event
            .fields
            .iter()
            .filter_map(|field| match field.value {
                FieldValue::Code(value) => Some((field.key.into(), value.into())),
                FieldValue::Explanation(value) => Some((field.key.into(), value.as_str().into())),
                _ => None,
            })
            .collect();
        self.0
            .lock()
            .unwrap()
            .push((event.descriptor.code.as_str().into(), fields));
        Ok(())
    }
}

#[test]
#[ignore = "requires the isolated server started by scripts/check-log-trace-redis.py"]
fn live_redis_reports_operations_and_authentication_without_payloads() {
    let port: u16 = std::env::var("PRODUCT_OS_TEST_REDIS_PORT")
        .expect("isolated Redis port")
        .parse()
        .expect("valid port");
    let capture = Box::leak(Box::new(Capture::default()));
    let trace = LogTrace::from_static(capture);
    let config = KeyValueStore {
        enabled: true,
        kind: KeyValueKind::Redis,
        host: "127.0.0.1".into(),
        port,
        password: Some("logtrace-test-only".into()),
        pool_size: 1,
        prefix: Some("PRIVATE_PREFIX".into()),
        ..Default::default()
    };
    let mut kv = ProductOSKeyValueStore::try_new(&config).unwrap();
    kv.set_log_trace(trace.clone());
    kv.connect().unwrap();
    kv.set_group("PRIVATE_GROUP");
    kv.group_set("PRIVATE_KEY", "PRIVATE_VALUE").unwrap();
    assert_eq!(kv.group_get("PRIVATE_KEY").unwrap(), "PRIVATE_VALUE");
    assert_eq!(kv.group_find(None).unwrap().len(), 1);
    kv.group_remove("PRIVATE_KEY").unwrap();
    assert!(kv.group_get("PRIVATE_KEY").is_err());
    kv.disconnect().unwrap();

    let mut invalid = ProductOSKeyValueStore::try_new(&KeyValueStore {
        password: Some("PRIVATE_WRONG_PASSWORD".into()),
        ..config.clone()
    })
    .unwrap();
    invalid.set_log_trace(trace.clone());
    assert!(invalid.connect().is_err());

    let mut queue = ProductOSQueueStore::try_new(&QueueStore {
        enabled: true,
        kind: QueueKind::Redis,
        host: "127.0.0.1".into(),
        port,
        password: Some("logtrace-test-only".into()),
        pool_size: 1,
        prefix: Some("PRIVATE_PREFIX".into()),
        ..Default::default()
    })
    .unwrap();
    queue.set_log_trace(trace);
    queue.connect().unwrap();
    queue.set_queue("PRIVATE_QUEUE");
    queue.queue_push("PRIVATE_FIRST").unwrap();
    queue.queue_push("PRIVATE_SECOND").unwrap();
    assert_eq!(queue.queue_pop().unwrap(), "PRIVATE_FIRST");
    assert_eq!(queue.queue_pop().unwrap(), "PRIVATE_SECOND");
    assert!(queue.queue_pop().is_err());
    queue.disconnect().unwrap();

    let rows = capture.0.lock().unwrap();
    for reason in ["value_missing", "queue_empty", "authentication_failed"] {
        assert!(
            rows.iter().any(|(_, fields)| fields
                .iter()
                .any(|(key, value)| key == "reason" && value == reason)),
            "missing {reason} in {rows:?}"
        );
    }
    assert!(rows
        .iter()
        .any(|(code, _)| code == "product_os.store.operation.completed"));
    assert!(!format!("{rows:?}").contains("PRIVATE_"));
    assert!(!format!("{rows:?}").contains("logtrace-test-only"));
}
