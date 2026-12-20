#![cfg(any())]

//! Retained historical LanceDB tests. The backend was removed because its
//! dependency graph selects Ring and cannot meet the repository crypto policy.

use product_os_store::{
    ChunkVectorRecord, CollectionMeta, DenseSearchQuery, ProductOSVectorStore, VectorKind,
    VectorMetric, VectorStore,
};
use tempfile::tempdir;

fn hash_to_vec(text: &str, dim: usize) -> Vec<f32> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    let seed = hasher.finish();
    (0..dim)
        .map(|i| {
            let v = seed.wrapping_add(i as u64);
            ((v % 1000) as f32) / 1000.0
        })
        .collect()
}

fn make_record(doc_seed: &str, text: &str, ord: u32, dim: usize) -> ChunkVectorRecord {
    let doc_id = format!("docs:{doc_seed}");
    let content_hash = format!("hash:{text}");
    let chunk_id = format!("{doc_id}:{ord}:{content_hash}");
    let meta = serde_json::json!({
        "source_kind": "local_folder",
        "source_id": "docs",
        "source_uri": format!("/tmp/{doc_seed}"),
    });
    ChunkVectorRecord {
        chunk_id,
        doc_id: doc_id.clone(),
        parent_chunk_id: None,
        ord,
        content_hash,
        text: text.to_string(),
        vector: hash_to_vec(text, dim),
        source_id: Some("docs".into()),
        source_kind: Some("local_folder".into()),
        source_uri: Some(format!("/tmp/{doc_seed}")),
        metadata_json: serde_json::to_string(&meta).unwrap(),
        span_start: None,
        span_end: None,
    }
}

#[tokio::test]
async fn lancedb_round_trips_upsert_search_delete() {
    let tmp = tempdir().unwrap();
    let config = VectorStore {
        enabled: true,
        kind: VectorKind::Lancedb,
        path: tmp.path().join("lance").display().to_string(),
        database_url: String::new(),
        prefix: None,
    };
    let mut store = ProductOSVectorStore::try_new(&config).unwrap();
    store.connect().await.unwrap();

    let spec = CollectionMeta {
        name: "chunks".into(),
        model_id: "hash-embedder".into(),
        dim: 32,
        metric: VectorMetric::Cosine,
    };
    store.ensure_collection(&spec).await.unwrap();

    let alpha = make_record(
        "alpha",
        "The deployment runbook lives at platform/deploy.",
        0,
        32,
    );
    let beta = make_record("beta", "Incident response procedures and on-call.", 0, 32);

    store
        .upsert("chunks", &[alpha.clone(), beta.clone()])
        .await
        .unwrap();

    let qvec = hash_to_vec("Incident response procedures and on-call.", 32);
    let hits = store
        .search(&DenseSearchQuery {
            collection: "chunks".into(),
            embedding: qvec,
            k: 2,
            filter_sql: None,
        })
        .await
        .unwrap();
    assert!(!hits.is_empty());
    assert_eq!(hits[0].record.chunk_id, beta.chunk_id);

    store.delete_by_doc("chunks", &beta.doc_id).await.unwrap();

    let hits_after = store
        .search(&DenseSearchQuery {
            collection: "chunks".into(),
            embedding: hash_to_vec("Incident response procedures and on-call.", 32),
            k: 2,
            filter_sql: None,
        })
        .await
        .unwrap();
    assert!(
        hits_after
            .iter()
            .all(|h| h.record.chunk_id != beta.chunk_id),
        "beta should be gone after delete_by_doc"
    );
}
