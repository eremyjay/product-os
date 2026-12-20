//! Tests for the MemoryMapped store paradigm — covers Sink, in-RAM Memory, and LMDB backends.
//!
//! Run with all backends enabled:
//!
//! ```sh
//! cargo test --features "memory_mapped_store memory_memory_mapped_store lmdb_memory_mapped_store" \
//!     --test memory_mapped_tests
//! ```

#![cfg(feature = "memory_mapped_store")]

use product_os_store::{
    MemoryMappedAccessMode, MemoryMappedBatchOp, MemoryMappedKind, MemoryMappedStore,
    ProductOSMemoryMappedStore,
};

fn make_store(kind: MemoryMappedKind, path: Option<String>) -> ProductOSMemoryMappedStore {
    let cfg = MemoryMappedStore {
        enabled: true,
        kind,
        path,
        read_only: false,
        max_size_bytes: Some(1 << 26), // 64 MiB is plenty for tests
        max_groups: Some(8),
        prefix: None,
    };
    let mut s = ProductOSMemoryMappedStore::try_new(&cfg).expect("try_new");
    s.set_access_mode(MemoryMappedAccessMode::ReadWrite);
    s.connect().expect("connect");
    s
}

fn round_trip(kind: MemoryMappedKind, path: Option<String>) {
    let mut store = make_store(kind, path);
    store.ensure_group("edges").expect("ensure_group");
    store.set_group("edges");

    // Single put/get/remove
    store.group_set(b"alpha", b"value-A").expect("set alpha");
    store.group_set(b"beta", b"value-B").expect("set beta");
    let v = store.group_get(b"alpha").expect("get alpha");
    assert_eq!(v.as_deref(), Some(b"value-A".as_slice()));
    let removed = store.group_remove(b"beta").expect("remove beta");
    assert!(removed);
    assert_eq!(store.group_get(b"beta").expect("get beta after rm"), None);
}

fn range_scan(kind: MemoryMappedKind, path: Option<String>) {
    let mut store = make_store(kind, path);
    store.ensure_group("edges").expect("ensure_group");
    store.set_group("edges");

    // Insert 10 keys with a (from, to) compound-style layout.
    for to in 0u8..10 {
        let key = [1u8, 0, 0, 0, 0, 0, 0, 0, 0, to]; // pretend (from=1, padding, to)
        let val = [to, 99];
        store.group_set(&key, &val).expect("set");
    }
    // Plus a few entries under a different `from` prefix that should NOT show up.
    for to in 0u8..3 {
        let key = [2u8, 0, 0, 0, 0, 0, 0, 0, 0, to];
        store.group_set(&key, &[to, 88]).expect("set");
    }

    let start = [1u8, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let end = [1u8, 0, 0, 0, 0, 0, 0, 0, 0, 255];
    let got = store.group_range(&start, &end, 100).expect("range");
    assert_eq!(got.len(), 10, "range should only see from=1 prefix");
    for (i, (k, v)) in got.iter().enumerate() {
        assert_eq!(k[0], 1);
        assert_eq!(v[0] as usize, i);
    }

    // Limit honoured.
    let limited = store.group_range(&start, &end, 3).expect("range limited");
    assert_eq!(limited.len(), 3);
}

fn batch_atomicity(kind: MemoryMappedKind, path: Option<String>) {
    let mut store = make_store(kind, path);
    store.ensure_group("edges").expect("ensure edges");
    store.ensure_group("unigrams").expect("ensure unigrams");

    let ops = vec![
        MemoryMappedBatchOp::put("edges", b"e1".to_vec(), b"weight1".to_vec()),
        MemoryMappedBatchOp::put("edges", b"e2".to_vec(), b"weight2".to_vec()),
        MemoryMappedBatchOp::put("unigrams", b"u1".to_vec(), b"count1".to_vec()),
    ];
    store.batch_write(&ops).expect("batch_write");

    assert_eq!(
        store.group_specific_get(b"e1", "edges").expect("get e1"),
        Some(b"weight1".to_vec())
    );
    assert_eq!(
        store.group_specific_get(b"u1", "unigrams").expect("get u1"),
        Some(b"count1".to_vec())
    );
    assert_eq!(store.group_specific_len("edges").expect("len edges"), 2);
    assert_eq!(
        store.group_specific_len("unigrams").expect("len unigrams"),
        1
    );

    // Mixed batch: one delete + one put.
    let ops2 = vec![
        MemoryMappedBatchOp::delete("edges", b"e1".to_vec()),
        MemoryMappedBatchOp::put("edges", b"e3".to_vec(), b"weight3".to_vec()),
    ];
    store.batch_write(&ops2).expect("batch_write 2");
    assert_eq!(
        store.group_specific_get(b"e1", "edges").expect("get e1"),
        None
    );
    assert_eq!(
        store.group_specific_get(b"e3", "edges").expect("get e3"),
        Some(b"weight3".to_vec())
    );
}

#[test]
fn sink_round_trip_is_noop() {
    let mut store = make_store(MemoryMappedKind::Sink, None);
    store.set_group("anything");
    store.group_set(b"k", b"v").expect("sink set ok");
    assert_eq!(store.group_get(b"k").expect("sink get"), None);
    assert_eq!(store.group_len().expect("sink len"), 0);
}

#[cfg(feature = "memory_memory_mapped_store")]
#[test]
fn memory_backend_round_trip() {
    round_trip(MemoryMappedKind::Memory, None);
}

#[cfg(feature = "memory_memory_mapped_store")]
#[test]
fn memory_backend_range_scan() {
    range_scan(MemoryMappedKind::Memory, None);
}

#[cfg(feature = "memory_memory_mapped_store")]
#[test]
fn memory_backend_batch_atomicity() {
    batch_atomicity(MemoryMappedKind::Memory, None);
}

#[cfg(feature = "lmdb_memory_mapped_store")]
#[test]
fn lmdb_backend_round_trip() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().to_string_lossy().into_owned();
    round_trip(MemoryMappedKind::Lmdb, Some(path));
}

#[cfg(feature = "lmdb_memory_mapped_store")]
#[test]
fn lmdb_backend_range_scan() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().to_string_lossy().into_owned();
    range_scan(MemoryMappedKind::Lmdb, Some(path));
}

#[cfg(feature = "lmdb_memory_mapped_store")]
#[test]
fn lmdb_backend_batch_atomicity() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().to_string_lossy().into_owned();
    batch_atomicity(MemoryMappedKind::Lmdb, Some(path));
}

#[cfg(feature = "lmdb_memory_mapped_store")]
#[test]
fn lmdb_persists_across_open_close() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().to_string_lossy().into_owned();

    // Phase 1: write then disconnect.
    {
        let mut store = make_store(MemoryMappedKind::Lmdb, Some(path.clone()));
        store.ensure_group("g").expect("ensure");
        store.set_group("g");
        store.group_set(b"k", b"v").expect("set");
        store.disconnect().expect("disconnect");
    }

    // Phase 2: re-open, value still there.
    {
        let mut store = make_store(MemoryMappedKind::Lmdb, Some(path));
        store.set_group("g");
        let v = store.group_get(b"k").expect("re-open get");
        assert_eq!(v.as_deref(), Some(b"v".as_slice()));
    }
}
