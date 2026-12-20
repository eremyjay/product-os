//! PostgreSQL pgvector integration tests.
//!
//! Requires Postgres with the `vector` extension. Set `PGVECTOR_TEST_DATABASE_URL`, e.g.:
//! `postgres://postgres:postgres@localhost:5432/semantic_test`

use product_os_store::{
    ChunkVectorRecord, CollectionMeta, DenseSearchQuery, ProductOSStoreError, ProductOSVectorStore,
    VectorKind, VectorMetric, VectorStore,
};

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
async fn pgvector_round_trips_upsert_search_delete() {
    let url = match std::env::var("PGVECTOR_TEST_DATABASE_URL") {
        Ok(u) if !u.is_empty() => u,
        _ => {
            eprintln!("skipping pgvector_round_trips: set PGVECTOR_TEST_DATABASE_URL");
            return;
        }
    };

    let config = VectorStore {
        enabled: true,
        kind: VectorKind::Pgvector,
        path: String::new(),
        database_url: url,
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

    // All pgvector distance operators return float8. Use unit vectors so
    // nearest-neighbor ordering is unambiguous for each metric.
    for (collection, metric) in [
        ("l2_chunks", VectorMetric::L2),
        ("dot_chunks", VectorMetric::Dot),
    ] {
        let spec = CollectionMeta {
            name: collection.into(),
            model_id: "unit-vectors".into(),
            dim: 32,
            metric,
        };
        store.ensure_collection(&spec).await.unwrap();
        let mut first = alpha.clone();
        first.vector = vec![0.0; 32];
        first.vector[0] = 1.0;
        let mut second = beta.clone();
        second.vector = vec![0.0; 32];
        second.vector[1] = 1.0;
        second.parent_chunk_id = Some(first.chunk_id.clone());
        second.span_start = Some(10);
        second.span_end = Some(20);
        store
            .upsert(collection, &[first, second.clone()])
            .await
            .unwrap();
        let hits = store
            .search(&DenseSearchQuery {
                collection: collection.into(),
                embedding: second.vector.clone(),
                k: 2,
                filter_sql: None,
            })
            .await
            .unwrap();
        assert_eq!(hits[0].record.chunk_id, second.chunk_id);
        assert!((hits[0].score - 1.0).abs() < 1e-6);
        let records = store
            .get(collection, &[second.chunk_id.clone()])
            .await
            .unwrap();
        assert_eq!(records[0].parent_chunk_id, second.parent_chunk_id);
        assert_eq!(records[0].span_start, Some(10));
        assert_eq!(records[0].span_end, Some(20));
    }

    let mut accepted = alpha.clone();
    accepted.chunk_id = "partial-'\\-accepted".into();
    let mut rejected = beta.clone();
    rejected.chunk_id = "partial-rejected".into();
    rejected.text = "invalid\0text".into();
    let error = store
        .upsert("l2_chunks", &[accepted.clone(), rejected.clone()])
        .await
        .unwrap_err();
    match error {
        ProductOSStoreError::BatchError { progress, .. } => {
            assert_eq!(progress.statements_completed, 1);
            assert_eq!(progress.rows_affected, 1);
        }
        other => panic!("expected partial batch progress, got {other:?}"),
    }
    let records = store
        .get("l2_chunks", &[accepted.chunk_id, rejected.chunk_id])
        .await
        .unwrap();
    assert_eq!(records.len(), 1);
}
