//! Tantivy keyword store integration tests.

use product_os_store::{
    KeywordDocRecord, KeywordKind, KeywordSearchQuery, KeywordStore, ProductOSKeywordStore,
};

fn make_record(doc_seed: &str, text: &str, ord: u32) -> KeywordDocRecord {
    let doc_id = format!("docs:{doc_seed}");
    let content_hash = format!("hash:{text}");
    let chunk_id = format!("{doc_id}:{ord}:{content_hash}");
    let meta = serde_json::json!({
        "source_kind": "local_folder",
        "source_id": "docs",
        "source_uri": format!("/tmp/{doc_seed}"),
    });
    KeywordDocRecord {
        chunk_id,
        doc_id: doc_id.clone(),
        parent_chunk_id: None,
        ord,
        content_hash,
        text: text.to_string(),
        keyword_index_text: String::new(),
        source_id: Some("docs".into()),
        source_kind: Some("local_folder".into()),
        source_uri: Some(format!("/tmp/{doc_seed}")),
        last_modified: None,
        metadata_json: serde_json::to_string(&meta).unwrap(),
        span_start: None,
        span_end: None,
    }
}

#[tokio::test]
async fn tantivy_upsert_search_delete_by_doc() {
    let tmp = tempfile::tempdir().unwrap();
    let config = KeywordStore {
        enabled: true,
        kind: KeywordKind::Tantivy,
        path: tmp.path().display().to_string(),
        prefix: None,
    };
    let mut store = ProductOSKeywordStore::try_new(&config).unwrap();
    store.connect().await.unwrap();

    let alpha = make_record(
        "alpha",
        "The deployment runbook lives at platform deploy.",
        0,
    );
    let beta = make_record("beta", "Incident response procedures and on-call.", 0);

    store
        .upsert("chunks", &[alpha.clone(), beta.clone()])
        .await
        .unwrap();

    let hits = store
        .search(&KeywordSearchQuery {
            collection: "chunks".into(),
            text: "incident on-call".into(),
            k: 2,
            filter: None,
        })
        .await
        .unwrap();
    assert!(!hits.is_empty());
    assert_eq!(hits[0].record.chunk_id, beta.chunk_id);

    store.delete_by_doc("chunks", &beta.doc_id).await.unwrap();

    let hits_after = store
        .search(&KeywordSearchQuery {
            collection: "chunks".into(),
            text: "incident on-call".into(),
            k: 2,
            filter: None,
        })
        .await
        .unwrap();
    assert!(
        hits_after
            .iter()
            .all(|h| h.record.chunk_id != beta.chunk_id),
        "beta should be removed after delete_by_doc"
    );
}

#[tokio::test]
async fn tantivy_preserves_newlines_in_stored_text() {
    let tmp = tempfile::tempdir().unwrap();
    let config = KeywordStore {
        enabled: true,
        kind: KeywordKind::Tantivy,
        path: tmp.path().display().to_string(),
        prefix: None,
    };
    let mut store = ProductOSKeywordStore::try_new(&config).unwrap();
    store.connect().await.unwrap();

    let body = "# Engineering runbook\n\n## Incident response\n\nWhen an alert fires.\nEscalate quickly.\n";
    let rec = make_record("runbook", body, 0);
    store.upsert("chunks", &[rec]).await.unwrap();

    let hits = store
        .search(&KeywordSearchQuery {
            collection: "chunks".into(),
            text: "incident alert".into(),
            k: 1,
            filter: None,
        })
        .await
        .unwrap();
    let got = &hits[0].record.text;
    assert!(
        got.contains("## Incident response\n\nWhen"),
        "expected newlines around headings; got: {got:?}"
    );
    assert!(
        !got.contains("responseWhen"),
        "must not concatenate lines: {got:?}"
    );
}

/// Simulates separate CLI processes: writer lock must not be held after upsert ends.
#[tokio::test]
async fn tantivy_second_store_can_search_after_first_drops_writer() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().display().to_string();
    let config = || KeywordStore {
        enabled: true,
        kind: KeywordKind::Tantivy,
        path: path.clone(),
        prefix: None,
    };

    {
        let mut store = ProductOSKeywordStore::try_new(&config()).unwrap();
        store.connect().await.unwrap();
        let rec = make_record("alpha", "deployment runbook platform", 0);
        store.upsert("chunks", &[rec]).await.unwrap();
    }

    {
        let mut store = ProductOSKeywordStore::try_new(&config()).unwrap();
        store.connect().await.unwrap();
        let hits = store
            .search(&KeywordSearchQuery {
                collection: "chunks".into(),
                text: "deployment".into(),
                k: 1,
                filter: None,
            })
            .await
            .unwrap();
        assert!(!hits.is_empty());
    }
}
