//! Tantivy-backed keyword store engine.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use parking_lot::Mutex;
use tantivy::collector::TopDocs;
use tantivy::query::{AllQuery, BooleanQuery, EmptyQuery, Occur, Query, QueryParser, TermQuery};
use tantivy::schema::{Field, IndexRecordOption, Schema, STORED, STRING, TEXT};
use tantivy::{Index, IndexReader, IndexWriter, ReloadPolicy, TantivyDocument, Term};

use crate::keyword_store::{
    KeywordDocRecord, KeywordFilter, KeywordSearchQuery, ProductOSKeywordStoreEngine,
    ScoredKeywordRecord,
};
use crate::{KeywordStore, ProductOSStoreError};

/// Tantivy BM25 keyword index rooted at `path`; each collection is a subdirectory.
pub struct ProductOSTantivyKeywordStore {
    root: PathBuf,
    collections: Arc<Mutex<HashMap<String, CollectionHandle>>>,
}

/// Read-only handle (search). Writers are opened per upsert/delete and dropped
/// after commit so CLI invocations and other processes can share the index dir.
struct CollectionHandle {
    index: Index,
    fields: SchemaFields,
    reader: IndexReader,
    /// Incremented on every writer commit; search reloads when this changes.
    commit_generation: Arc<AtomicU64>,
    last_reloaded_generation: Mutex<u64>,
    last_reload_at: Mutex<Instant>,
}

#[derive(Clone)]
struct SchemaFields {
    chunk_id: Field,
    doc_id: Field,
    parent_chunk_id: Field,
    order: Field,
    content_hash: Field,
    span_start: Field,
    span_end: Field,
    /// BM25-indexed body (tokenized; do not read back for display).
    text: Field,
    /// Exact chunk text round-trip (`STRING` avoids Tantivy `TEXT` newline loss).
    text_stored: Field,
    source_id: Field,
    source_kind: Field,
    source_uri: Field,
    last_modified: Field,
    metadata_json: Field,
}

fn build_schema() -> (Schema, SchemaFields) {
    let mut b = Schema::builder();
    let chunk_id = b.add_text_field("chunk_id", STRING | STORED);
    let doc_id = b.add_text_field("doc_id", STRING | STORED);
    let parent_chunk_id = b.add_text_field("parent_chunk_id", STRING | STORED);
    let order = b.add_u64_field("order", STORED);
    let content_hash = b.add_text_field("content_hash", STRING | STORED);
    let span_start = b.add_u64_field("span_start", STORED);
    let span_end = b.add_u64_field("span_end", STORED);
    let text = b.add_text_field("text", TEXT);
    let text_stored = b.add_text_field("text_stored", STRING | STORED);
    let source_id = b.add_text_field("source_id", STRING | STORED);
    let source_kind = b.add_text_field("source_kind", STRING | STORED);
    let source_uri = b.add_text_field("source_uri", STRING | STORED);
    let last_modified = b.add_text_field("last_modified", STRING | STORED);
    let metadata_json = b.add_text_field("metadata_json", STORED);
    let schema = b.build();
    let fields = SchemaFields {
        chunk_id,
        doc_id,
        parent_chunk_id,
        order,
        content_hash,
        span_start,
        span_end,
        text,
        text_stored,
        source_id,
        source_kind,
        source_uri,
        last_modified,
        metadata_json,
    };
    (schema, fields)
}

fn fields_from_index(index: &Index) -> Result<SchemaFields, ProductOSStoreError> {
    let schema = index.schema();
    let get = |name: &str| {
        schema.get_field(name).map_err(|e| {
            ProductOSStoreError::KeywordStoreError(format!("schema field '{name}': {e}"))
        })
    };
    let text = get("text")?;
    let text_stored = schema.get_field("text_stored").unwrap_or(text);
    Ok(SchemaFields {
        chunk_id: get("chunk_id")?,
        doc_id: get("doc_id")?,
        parent_chunk_id: get("parent_chunk_id")?,
        order: get("order")?,
        content_hash: get("content_hash")?,
        span_start: get("span_start")?,
        span_end: get("span_end")?,
        text,
        text_stored,
        source_id: get("source_id")?,
        source_kind: get("source_kind")?,
        source_uri: get("source_uri")?,
        last_modified: get("last_modified")?,
        metadata_json: get("metadata_json")?,
    })
}

impl ProductOSTantivyKeywordStore {
    pub fn new(config: &KeywordStore) -> Self {
        Self {
            root: PathBuf::from(&config.path),
            collections: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn new_handle(index: Index, fields: SchemaFields, reader: IndexReader) -> CollectionHandle {
        CollectionHandle {
            index,
            fields,
            reader,
            commit_generation: Arc::new(AtomicU64::new(0)),
            last_reloaded_generation: Mutex::new(0),
            last_reload_at: Mutex::new(Instant::now()),
        }
    }

    fn maybe_reload_reader(handle: &CollectionHandle) -> Result<(), ProductOSStoreError> {
        let gen = handle.commit_generation.load(Ordering::Acquire);
        let mut last_gen = handle.last_reloaded_generation.lock();
        if *last_gen >= gen {
            return Ok(());
        }
        let mut last_at = handle.last_reload_at.lock();
        if last_at.elapsed() < Duration::from_millis(50) && gen.saturating_sub(*last_gen) <= 1 {
            return Ok(());
        }
        handle
            .reader
            .reload()
            .map_err(|e| ProductOSStoreError::KeywordStoreError(e.to_string()))?;
        *last_gen = gen;
        *last_at = Instant::now();
        Ok(())
    }

    fn ensure_handle(&self, collection: &str) -> Result<CollectionHandle, ProductOSStoreError> {
        let mut g = self.collections.lock();
        if let Some(h) = g.get(collection) {
            return Ok(CollectionHandle {
                index: h.index.clone(),
                fields: h.fields.clone(),
                reader: h.reader.clone(),
                commit_generation: h.commit_generation.clone(),
                last_reloaded_generation: Mutex::new(*h.last_reloaded_generation.lock()),
                last_reload_at: Mutex::new(*h.last_reload_at.lock()),
            });
        }
        let collection_path = Path::new(collection);
        if collection.contains('/')
            || collection.contains('\\')
            || collection_path.components().count() != 1
            || !matches!(
                collection_path.components().next(),
                Some(Component::Normal(_))
            )
        {
            return Err(ProductOSStoreError::KeywordStoreError(
                "invalid collection name".into(),
            ));
        }
        let dir = self.root.join(collection_path);
        match std::fs::symlink_metadata(&dir) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                return Err(ProductOSStoreError::KeywordStoreError(
                    "collection path must not be a symlink".into(),
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(ProductOSStoreError::KeywordStoreError(error.to_string())),
        }
        std::fs::create_dir_all(&dir)
            .map_err(|e| ProductOSStoreError::KeywordStoreError(e.to_string()))?;
        let (schema, _) = build_schema();
        let index = if dir
            .read_dir()
            .map_err(|e| ProductOSStoreError::KeywordStoreError(e.to_string()))?
            .filter_map(|e| e.ok())
            .any(|e| {
                e.file_name()
                    .to_str()
                    .map(|n| n != "." && n != ".." && !n.starts_with('.'))
                    .unwrap_or(false)
            }) {
            Index::open_in_dir(&dir)
                .map_err(|e| ProductOSStoreError::KeywordStoreError(e.to_string()))?
        } else {
            Index::create_in_dir(&dir, schema)
                .map_err(|e| ProductOSStoreError::KeywordStoreError(e.to_string()))?
        };
        let fields = fields_from_index(&index)?;
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()
            .map_err(|e| ProductOSStoreError::KeywordStoreError(e.to_string()))?;
        let handle = Self::new_handle(index.clone(), fields.clone(), reader.clone());
        let ret = CollectionHandle {
            index: handle.index.clone(),
            fields: handle.fields.clone(),
            reader: handle.reader.clone(),
            commit_generation: handle.commit_generation.clone(),
            last_reloaded_generation: Mutex::new(*handle.last_reloaded_generation.lock()),
            last_reload_at: Mutex::new(*handle.last_reload_at.lock()),
        };
        g.insert(collection.to_string(), handle);
        Ok(ret)
    }

    /// Open an exclusive writer, run `f`, commit, and drop the writer (releases lock).
    async fn with_writer<R>(
        &self,
        collection: &str,
        f: impl FnOnce(&mut IndexWriter, &SchemaFields) -> Result<R, ProductOSStoreError>
            + Send
            + 'static,
    ) -> Result<R, ProductOSStoreError>
    where
        R: Send + 'static,
    {
        let handle = self.ensure_handle(collection)?;
        tokio::task::spawn_blocking(move || -> Result<R, ProductOSStoreError> {
            let mut writer = handle
                .index
                .writer(50_000_000)
                .map_err(|e| ProductOSStoreError::KeywordStoreError(e.to_string()))?;
            let result = f(&mut writer, &handle.fields)?;
            writer
                .commit()
                .map_err(|e| ProductOSStoreError::KeywordStoreError(e.to_string()))?;
            drop(writer);
            handle.commit_generation.fetch_add(1, Ordering::AcqRel);
            handle
                .reader
                .reload()
                .map_err(|e| ProductOSStoreError::KeywordStoreError(e.to_string()))?;
            *handle.last_reloaded_generation.lock() =
                handle.commit_generation.load(Ordering::Acquire);
            *handle.last_reload_at.lock() = Instant::now();
            Ok(result)
        })
        .await
        .map_err(|e| ProductOSStoreError::KeywordStoreError(format!("blocking join: {e}")))?
    }
}

#[async_trait]
impl ProductOSKeywordStoreEngine for ProductOSTantivyKeywordStore {
    fn kind(&self) -> &'static str {
        "tantivy"
    }

    async fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        std::fs::create_dir_all(&self.root)
            .map_err(|e| ProductOSStoreError::ConnectionError(e.to_string()))?;
        Ok(())
    }

    async fn upsert(
        &self,
        collection: &str,
        batch: &[KeywordDocRecord],
    ) -> Result<(), ProductOSStoreError> {
        let owned: Vec<KeywordDocRecord> = batch.to_vec();
        self.with_writer(collection, move |writer, f| {
            for rec in &owned {
                writer.delete_term(Term::from_field_text(f.chunk_id, &rec.chunk_id));
                let mut doc = TantivyDocument::default();
                doc.add_text(f.chunk_id, &rec.chunk_id);
                doc.add_text(f.doc_id, &rec.doc_id);
                doc.add_text(
                    f.parent_chunk_id,
                    rec.parent_chunk_id.as_deref().unwrap_or(""),
                );
                doc.add_u64(f.order, rec.ord as u64);
                doc.add_text(f.content_hash, &rec.content_hash);
                if let (Some(s), Some(e)) = (rec.span_start, rec.span_end) {
                    doc.add_u64(f.span_start, s);
                    doc.add_u64(f.span_end, e);
                }
                let index_text = if rec.keyword_index_text.is_empty() {
                    &rec.text
                } else {
                    &rec.keyword_index_text
                };
                doc.add_text(f.text, index_text);
                if f.text_stored != f.text {
                    doc.add_text(f.text_stored, &rec.text);
                }
                doc.add_text(f.source_id, rec.source_id.as_deref().unwrap_or(""));
                doc.add_text(f.source_kind, rec.source_kind.as_deref().unwrap_or(""));
                doc.add_text(f.source_uri, rec.source_uri.as_deref().unwrap_or(""));
                doc.add_text(f.last_modified, rec.last_modified.as_deref().unwrap_or(""));
                doc.add_text(f.metadata_json, &rec.metadata_json);
                writer
                    .add_document(doc)
                    .map_err(|e| ProductOSStoreError::KeywordStoreError(e.to_string()))?;
            }
            Ok(())
        })
        .await
    }

    async fn delete_by_doc(
        &self,
        collection: &str,
        doc_id: &str,
    ) -> Result<(), ProductOSStoreError> {
        let doc_id = doc_id.to_string();
        self.with_writer(collection, move |writer, f| {
            writer.delete_term(Term::from_field_text(f.doc_id, &doc_id));
            Ok(())
        })
        .await
    }

    async fn search(
        &self,
        q: &KeywordSearchQuery,
    ) -> Result<Vec<ScoredKeywordRecord>, ProductOSStoreError> {
        let handle = self.ensure_handle(&q.collection)?;
        Self::maybe_reload_reader(&handle)?;
        let q_text = q.text.clone();
        let k = q.k.max(1);
        let filter = q.filter.clone();
        tokio::task::spawn_blocking(
            move || -> Result<Vec<ScoredKeywordRecord>, ProductOSStoreError> {
                let f = &handle.fields;
                let searcher = handle.reader.searcher();
                let mut parser = QueryParser::for_index(&handle.index, vec![f.text]);
                parser.set_conjunction_by_default();
                let base = parser
                    .parse_query(&q_text)
                    .map_err(|e| ProductOSStoreError::KeywordStoreError(e.to_string()))?;
                let query: Box<dyn Query> = match build_filter_query(&filter, f)? {
                    Some(filter_q) => Box::new(BooleanQuery::new(vec![
                        (Occur::Must, base),
                        (Occur::Must, filter_q),
                    ])),
                    None => base,
                };
                let hits = searcher
                    .search(&*query, &TopDocs::with_limit(k).order_by_score())
                    .map_err(|e| ProductOSStoreError::KeywordStoreError(e.to_string()))?;
                let mut out = Vec::with_capacity(hits.len());
                for (score, addr) in hits {
                    let doc: TantivyDocument = searcher
                        .doc(addr)
                        .map_err(|e| ProductOSStoreError::KeywordStoreError(e.to_string()))?;
                    if let Some(hit) = hydrate(&doc, f, score) {
                        out.push(hit);
                    }
                }
                Ok(out)
            },
        )
        .await
        .map_err(|e| ProductOSStoreError::KeywordStoreError(format!("blocking join: {e}")))?
    }
}

fn build_filter_query(
    filter: &Option<KeywordFilter>,
    f: &SchemaFields,
) -> Result<Option<Box<dyn Query>>, ProductOSStoreError> {
    let Some(filter) = filter.as_ref() else {
        return Ok(None);
    };
    filter_to_query(filter, f).map(Some)
}

fn filter_to_query(
    filter: &KeywordFilter,
    f: &SchemaFields,
) -> Result<Box<dyn Query>, ProductOSStoreError> {
    match filter {
        KeywordFilter::Eq { field, value } => {
            let field_id = map_filter_field(field, f).ok_or_else(|| {
                ProductOSStoreError::KeywordStoreError("unsupported keyword filter field".into())
            })?;
            Ok(Box::new(TermQuery::new(
                Term::from_field_text(field_id, value),
                IndexRecordOption::Basic,
            )))
        }
        KeywordFilter::In { field, values } => {
            let field_id = map_filter_field(field, f).ok_or_else(|| {
                ProductOSStoreError::KeywordStoreError("unsupported keyword filter field".into())
            })?;
            if values.is_empty() {
                return Ok(Box::new(EmptyQuery));
            }
            let parts: Vec<(Occur, Box<dyn Query>)> = values
                .iter()
                .map(|s| {
                    (
                        Occur::Should,
                        Box::new(TermQuery::new(
                            Term::from_field_text(field_id, s),
                            IndexRecordOption::Basic,
                        )) as Box<dyn Query>,
                    )
                })
                .collect();
            Ok(Box::new(BooleanQuery::new(parts)))
        }
        KeywordFilter::And(parts) => {
            if parts.is_empty() {
                return Ok(Box::new(AllQuery));
            }
            let qs = parts
                .iter()
                .map(|part| filter_to_query(part, f).map(|query| (Occur::Must, query)))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Box::new(BooleanQuery::new(qs)))
        }
        KeywordFilter::Or(parts) => {
            if parts.is_empty() {
                return Ok(Box::new(EmptyQuery));
            }
            let qs = parts
                .iter()
                .map(|part| filter_to_query(part, f).map(|query| (Occur::Should, query)))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Box::new(BooleanQuery::new(qs)))
        }
        KeywordFilter::Not(inner) => {
            let inner_q = filter_to_query(inner, f)?;
            Ok(Box::new(BooleanQuery::new(vec![(Occur::MustNot, inner_q)])))
        }
    }
}

fn map_filter_field(key: &str, f: &SchemaFields) -> Option<Field> {
    match key {
        "source_id" => Some(f.source_id),
        "source_kind" => Some(f.source_kind),
        "source_uri" => Some(f.source_uri),
        "doc_id" => Some(f.doc_id),
        _ => None,
    }
}

fn hydrate(doc: &TantivyDocument, f: &SchemaFields, score: f32) -> Option<ScoredKeywordRecord> {
    use tantivy::schema::Value;
    let chunk_id = doc
        .get_first(f.chunk_id)
        .and_then(|v| v.as_str())?
        .to_string();
    let doc_id = doc
        .get_first(f.doc_id)
        .and_then(|v| v.as_str())?
        .to_string();
    let parent_chunk_id = doc
        .get_first(f.parent_chunk_id)
        .and_then(|v| v.as_str())
        .and_then(|s| {
            if s.is_empty() {
                None
            } else {
                Some(s.to_string())
            }
        });
    let ord = doc.get_first(f.order).and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let content_hash = doc
        .get_first(f.content_hash)
        .and_then(|v| v.as_str())?
        .to_string();
    let span_start = doc.get_first(f.span_start).and_then(|v| v.as_u64());
    let span_end = doc.get_first(f.span_end).and_then(|v| v.as_u64());
    let text = doc
        .get_first(f.text_stored)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| doc.get_first(f.text).and_then(|v| v.as_str()))
        .unwrap_or("")
        .to_string();
    let source_id = doc
        .get_first(f.source_id)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let source_kind = doc
        .get_first(f.source_kind)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let source_uri = doc
        .get_first(f.source_uri)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let last_modified = doc
        .get_first(f.last_modified)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let metadata_json = doc
        .get_first(f.metadata_json)
        .and_then(|v| v.as_str())
        .unwrap_or("{}")
        .to_string();

    Some(ScoredKeywordRecord {
        record: KeywordDocRecord {
            chunk_id,
            doc_id,
            parent_chunk_id,
            ord,
            content_hash,
            text,
            keyword_index_text: String::new(),
            source_id,
            source_kind,
            source_uri,
            last_modified,
            metadata_json,
            span_start,
            span_end,
        },
        score,
    })
}
