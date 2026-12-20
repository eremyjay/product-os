//! Atomic operations on the named queues shared by the file and memory backends.
//! The stored length is the last allocated index and start is the last removed index.
use crate::{ProductOSStoreError, StoreFailureKind};
use redb::{Database, ReadableTable, TableDefinition};

fn name_with_prefix(prefix: Option<&str>, queue: &str) -> String {
    match prefix {
        Some(prefix) => format!("{prefix}:{queue}"),
        None => queue.to_owned(),
    }
}

fn error(kind: StoreFailureKind) -> ProductOSStoreError {
    ProductOSStoreError::backend_failure(
        kind,
        "queue_write",
        "Queue metadata or item unavailable".into(),
    )
}

pub(crate) fn push(
    database: Option<&Database>,
    prefix: Option<&str>,
    queue: &str,
    value: &str,
) -> Result<(), ProductOSStoreError> {
    let database = database.ok_or_else(|| {
        ProductOSStoreError::backend_failure(
            StoreFailureKind::NotConnected,
            "queue_access",
            "Queue store is not connected".into(),
        )
    })?;
    let name = name_with_prefix(prefix, queue);
    let start_key = format!("{name}:start");
    let end_key = format!("{name}:length");
    let transaction = database
        .begin_write()
        .map_err(|e| ProductOSStoreError::from_redb(e, "queue_write"))?;
    let (start, end) = {
        let table = transaction
            .open_table(TableDefinition::<&str, u32>::new("queue_lengths"))
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_read"))?;
        let start = table
            .get(start_key.as_str())
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_read"))?
            .map(|v| v.value())
            .unwrap_or(0);
        let end = table
            .get(end_key.as_str())
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_read"))?
            .map(|v| v.value())
            .unwrap_or(0);
        (start, end)
    };
    if start > end {
        return Err(error(StoreFailureKind::Corrupted));
    }
    // Reset an empty queue before allocating its next index.
    let (start, end) = if start == end { (0, 0) } else { (start, end) };
    let next = end
        .checked_add(1)
        .ok_or_else(|| error(StoreFailureKind::ValueTooLarge))?;
    {
        let mut table = transaction
            .open_table(TableDefinition::<u32, &str>::new(name.as_str()))
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_write"))?;
        if table
            .insert(next, value)
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_write"))?
            .is_some()
        {
            return Err(error(StoreFailureKind::Corrupted));
        }
    }
    {
        let mut table = transaction
            .open_table(TableDefinition::<&str, u32>::new("queue_lengths"))
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_write"))?;
        table
            .insert(start_key.as_str(), start)
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_write"))?;
        table
            .insert(end_key.as_str(), next)
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_write"))?;
    }
    transaction
        .commit()
        .map_err(|e| ProductOSStoreError::from_redb(e, "queue_commit"))
}

pub(crate) fn take(
    database: Option<&Database>,
    prefix: Option<&str>,
    queue: &str,
) -> Result<String, ProductOSStoreError> {
    let database = database.ok_or_else(|| {
        ProductOSStoreError::backend_failure(
            StoreFailureKind::NotConnected,
            "queue_access",
            "Queue store is not connected".into(),
        )
    })?;
    let name = name_with_prefix(prefix, queue);
    let start_key = format!("{name}:start");
    let end_key = format!("{name}:length");
    let transaction = database
        .begin_write()
        .map_err(|e| ProductOSStoreError::from_redb(e, "queue_write"))?;
    let (start, end) = {
        let table = transaction
            .open_table(TableDefinition::<&str, u32>::new("queue_lengths"))
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_read"))?;
        let start = table
            .get(start_key.as_str())
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_read"))?
            .map(|v| v.value())
            .unwrap_or(0);
        let end = table
            .get(end_key.as_str())
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_read"))?
            .map(|v| v.value())
            .unwrap_or(0);
        (start, end)
    };
    if start > end {
        return Err(error(StoreFailureKind::Corrupted));
    }
    if start == end {
        return Err(ProductOSStoreError::backend_failure(
            StoreFailureKind::QueueEmpty,
            "queue_read",
            "Queue is empty".into(),
        ));
    }
    let index = start + 1;
    let value = {
        let mut table = transaction
            .open_table(TableDefinition::<u32, &str>::new(name.as_str()))
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_read"))?;
        let value = table
            .remove(index)
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_write"))?
            .map(|v| v.value().to_owned())
            .ok_or_else(|| error(StoreFailureKind::Corrupted))?;
        value
    };
    let (next_start, next_end) = if end - start == 1 {
        (0, 0)
    } else {
        (start + 1, end)
    };
    {
        let mut table = transaction
            .open_table(TableDefinition::<&str, u32>::new("queue_lengths"))
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_write"))?;
        table
            .insert(start_key.as_str(), next_start)
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_write"))?;
        table
            .insert(end_key.as_str(), next_end)
            .map_err(|e| ProductOSStoreError::from_redb(e, "queue_write"))?;
    }
    transaction
        .commit()
        .map_err(|e| ProductOSStoreError::from_redb(e, "queue_commit"))?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use crate::{ProductOSQueueStore, QueueKind, QueueStore, StoreFailureKind};

    fn check_queue(store: &ProductOSQueueStore) {
        let empty = || {
            let error = store.queue_specific_remove("first").unwrap_err();
            assert!(matches!(
                error,
                crate::ProductOSStoreError::BackendError {
                    kind: StoreFailureKind::QueueEmpty,
                    ..
                }
            ));
        };
        empty();
        for value in ["a", "b", "c"] {
            store.queue_specific_push(value, "first").unwrap();
        }
        store.queue_specific_push("other", "second").unwrap();
        assert_eq!(store.queue_specific_remove("first").unwrap(), "a");
        assert_eq!(store.queue_specific_pop("first").unwrap(), "b");
        store.queue_specific_push("d", "first").unwrap();
        assert_eq!(store.queue_specific_remove("first").unwrap(), "c");
        assert_eq!(store.queue_specific_remove("first").unwrap(), "d");
        empty();
        assert_eq!(store.queue_specific_remove("second").unwrap(), "other");
        store.queue_specific_push("again", "first").unwrap();
        assert_eq!(store.queue_specific_pop("first").unwrap(), "again");
        empty();
    }

    #[cfg(feature = "memory_queue_store")]
    #[test]
    fn memory_queue_fifo_and_reuse() {
        let mut config = QueueStore::default();
        config.kind = QueueKind::Memory;
        config.prefix = Some("test".into());
        let mut store = ProductOSQueueStore::try_new(&config).unwrap();
        store.connect().unwrap();
        check_queue(&store);
    }

    #[cfg(feature = "file_queue_store")]
    #[test]
    fn file_queue_fifo_and_reopen() {
        let directory = tempfile::tempdir().unwrap();
        let mut config = QueueStore::default();
        config.kind = QueueKind::File;
        config.db_name = Some(
            directory
                .path()
                .join("queue")
                .to_string_lossy()
                .into_owned(),
        );
        config.prefix = Some("test".into());
        let mut store = ProductOSQueueStore::try_new(&config).unwrap();
        store.connect().unwrap();
        check_queue(&store);
        store.queue_specific_push("persisted", "first").unwrap();
        drop(store);
        let mut reopened = ProductOSQueueStore::try_new(&config).unwrap();
        reopened.connect().unwrap();
        assert_eq!(
            reopened.queue_specific_remove("first").unwrap(),
            "persisted"
        );
    }

    #[cfg(feature = "memory_queue_store")]
    #[test]
    fn concurrent_queue_pushes_do_not_overwrite_each_other() {
        let mut config = QueueStore::default();
        config.kind = QueueKind::Memory;
        let mut store = ProductOSQueueStore::try_new(&config).unwrap();
        store.connect().unwrap();
        let store = std::sync::Arc::new(store);
        let threads: Vec<_> = (0..4)
            .map(|worker| {
                let store = store.clone();
                std::thread::spawn(move || {
                    for item in 0..25 {
                        store
                            .queue_specific_push(&format!("{worker}-{item}"), "shared")
                            .unwrap();
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let mut values = std::collections::HashSet::new();
        for _ in 0..100 {
            values.insert(store.queue_specific_remove("shared").unwrap());
        }
        assert_eq!(values.len(), 100);
        assert!(matches!(
            store.queue_specific_remove("shared"),
            Err(crate::ProductOSStoreError::BackendError {
                kind: StoreFailureKind::QueueEmpty,
                ..
            })
        ));
    }
}
