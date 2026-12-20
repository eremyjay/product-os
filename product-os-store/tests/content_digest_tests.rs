#![cfg(feature = "memory_mapped_store")]

use product_os_store::{
    binary_keys, MemoryMappedAccessMode, MemoryMappedKind, MemoryMappedStore,
    ProductOSMemoryMappedStore,
};

fn make_store(kind: MemoryMappedKind, path: Option<String>) -> ProductOSMemoryMappedStore {
    let cfg = MemoryMappedStore {
        enabled: true,
        kind,
        path,
        read_only: false,
        max_size_bytes: Some(1 << 26),
        max_groups: Some(8),
        prefix: None,
    };
    let mut s = ProductOSMemoryMappedStore::try_new(&cfg).expect("try_new");
    s.set_access_mode(MemoryMappedAccessMode::ReadWrite);
    s.connect().expect("connect");
    s
}

#[test]
#[cfg(feature = "memory_memory_mapped_store")]
fn memory_content_digest_stable() {
    let mut store = make_store(MemoryMappedKind::Memory, None);
    store.ensure_group("lexicon").expect("ensure");
    store.ensure_group("concepts").expect("ensure");

    let k1 = binary_keys::encode_u32(1);
    let k2 = binary_keys::encode_u32(2);
    store
        .group_specific_set(&k1, b"hello", "lexicon")
        .expect("set");
    store
        .group_specific_set(&k2, b"world", "lexicon")
        .expect("set");
    store
        .group_specific_set(&k1, b"c1", "concepts")
        .expect("set");

    let d1 = store
        .content_digest(&["concepts", "lexicon"])
        .expect("digest");
    let d2 = store
        .content_digest(&["lexicon", "concepts"])
        .expect("digest");
    assert_eq!(d1, d2, "group order should not affect digest");

    store
        .group_specific_set(&k2, b"c2", "concepts")
        .expect("set");
    let d3 = store
        .content_digest(&["concepts", "lexicon"])
        .expect("digest");
    assert_ne!(d1, d3);
}
