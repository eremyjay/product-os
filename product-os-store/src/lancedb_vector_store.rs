//! LanceDB-backed vector store engine.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use arrow_array::builder::{
    FixedSizeListBuilder, Float32Builder, StringBuilder, UInt32Builder, UInt64Builder,
};
use arrow_array::{Array, RecordBatch, RecordBatchIterator, RecordBatchReader, StringArray};
use arrow_schema::{DataType, Field, Schema, SchemaRef};
use async_trait::async_trait;
use futures::TryStreamExt;
use lancedb::query::{ExecutableQuery, QueryBase};
use parking_lot::RwLock;

use crate::vector_store::{
    ChunkVectorRecord, CollectionMeta, DenseSearchQuery, ProductOSVectorStoreEngine,
    ScoredVectorRecord,
};
use crate::{ProductOSStoreError, VectorStore};

const COL_CHUNK_ID: &str = "chunk_id";
const COL_DOC_ID: &str = "doc_id";
const COL_PARENT: &str = "parent_chunk_id";
const COL_ORDER: &str = "ord";
const COL_CONTENT_HASH: &str = "content_hash";
const COL_TEXT: &str = "text";
const COL_VECTOR: &str = "vector";
const COL_SOURCE_ID: &str = "source_id";
const COL_SOURCE_KIND: &str = "source_kind";
const COL_SOURCE_URI: &str = "source_uri";
const COL_METADATA_JSON: &str = "metadata_json";
const COL_SPAN_START: &str = "span_start";
const COL_SPAN_END: &str = "span_end";
const IVF_MIN_CHUNKS: usize = 1000;
const IVF_NPROBES: usize = 20;

/// LanceDB implementation of [`ProductOSVectorStoreEngine`].
pub struct ProductOSLanceDbVectorStore {
    conn: Option<lancedb::Connection>,
    path: PathBuf,
    specs: Arc<RwLock<HashMap<String, CollectionMeta>>>,
    upserted_chunks: Arc<AtomicUsize>,
    ann_index_built: Arc<RwLock<HashSet<String>>>,
}

impl std::fmt::Debug for ProductOSLanceDbVectorStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProductOSLanceDbVectorStore")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl ProductOSLanceDbVectorStore {
    pub fn new(config: &VectorStore) -> Self {
        Self {
            conn: None,
            path: PathBuf::from(&config.path),
            specs: Arc::new(RwLock::new(HashMap::new())),
            upserted_chunks: Arc::new(AtomicUsize::new(0)),
            ann_index_built: Arc::new(RwLock::new(HashSet::new())),
        }
    }

    fn conn(&self) -> Result<&lancedb::Connection, ProductOSStoreError> {
        self.conn.as_ref().ok_or_else(|| {
            ProductOSStoreError::ConnectionError(
                "LanceDB vector store not connected; call connect() first".into(),
            )
        })
    }

    fn physical_name(&self, spec: &CollectionMeta) -> String {
        physical_table_name(&spec.name, &spec.model_id, spec.dim)
    }

    fn spec_for(&self, collection: &str) -> Result<CollectionMeta, ProductOSStoreError> {
        self.specs.read().get(collection).cloned().ok_or_else(|| {
            ProductOSStoreError::VectorStoreError(format!(
                "collection {collection} not ensured; call ensure_collection first"
            ))
        })
    }

    async fn open_table(
        &self,
        collection: &str,
    ) -> Result<(lancedb::Table, CollectionMeta), ProductOSStoreError> {
        let spec = self.spec_for(collection)?;
        let phys = self.physical_name(&spec);
        let table = self
            .conn()?
            .open_table(&phys)
            .execute()
            .await
            .map_err(|e| {
                ProductOSStoreError::VectorStoreError(format!("open table {phys}: {e}"))
            })?;
        Ok((table, spec))
    }

    async fn maybe_build_vector_index(
        &self,
        collection: &str,
        table: &lancedb::Table,
    ) -> Result<(), ProductOSStoreError> {
        if self.ann_index_built.read().contains(collection) {
            return Ok(());
        }
        if self.upserted_chunks.load(Ordering::Relaxed) < IVF_MIN_CHUNKS {
            return Ok(());
        }
        use lancedb::index::Index;
        table
            .create_index(&[COL_VECTOR], Index::Auto)
            .execute()
            .await
            .map_err(|e| ProductOSStoreError::VectorStoreError(format!("create_index: {e}")))?;
        self.ann_index_built.write().insert(collection.to_string());
        Ok(())
    }
}

fn physical_table_name(logical: &str, model_id: &str, dim: usize) -> String {
    let sanitize = |s: &str| {
        s.chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .collect::<String>()
    };
    format!("{}__{}__{}", sanitize(logical), sanitize(model_id), dim)
}

fn build_schema(dim: usize) -> SchemaRef {
    let item = Field::new("item", DataType::Float32, true);
    Arc::new(Schema::new(vec![
        Field::new(COL_CHUNK_ID, DataType::Utf8, false),
        Field::new(COL_DOC_ID, DataType::Utf8, false),
        Field::new(COL_PARENT, DataType::Utf8, true),
        Field::new(COL_ORDER, DataType::UInt32, false),
        Field::new(COL_CONTENT_HASH, DataType::Utf8, false),
        Field::new(COL_TEXT, DataType::Utf8, false),
        Field::new(
            COL_VECTOR,
            DataType::FixedSizeList(Arc::new(item), dim as i32),
            false,
        ),
        Field::new(COL_SOURCE_ID, DataType::Utf8, true),
        Field::new(COL_SOURCE_KIND, DataType::Utf8, true),
        Field::new(COL_SOURCE_URI, DataType::Utf8, true),
        Field::new(COL_METADATA_JSON, DataType::Utf8, true),
        Field::new(COL_SPAN_START, DataType::UInt64, true),
        Field::new(COL_SPAN_END, DataType::UInt64, true),
    ]))
}

#[async_trait]
impl ProductOSVectorStoreEngine for ProductOSLanceDbVectorStore {
    fn kind(&self) -> &'static str {
        "lancedb"
    }

    async fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        if self.conn.is_some() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.path)
            .map_err(|e| ProductOSStoreError::ConnectionError(e.to_string()))?;
        let uri = self.path.to_string_lossy().into_owned();
        let conn = lancedb::connect(&uri)
            .execute()
            .await
            .map_err(|e| ProductOSStoreError::ConnectionError(format!("lancedb connect: {e}")))?;
        self.conn = Some(conn);
        Ok(())
    }

    async fn ensure_collection(&self, spec: &CollectionMeta) -> Result<(), ProductOSStoreError> {
        {
            let mut g = self.specs.write();
            if let Some(existing) = g.get(&spec.name) {
                if existing.model_id != spec.model_id || existing.dim != spec.dim {
                    return Err(ProductOSStoreError::EmbedderMismatch {
                        collection_model: existing.model_id.clone(),
                        collection_dim: existing.dim,
                        embedder_model: spec.model_id.clone(),
                        embedder_dim: spec.dim,
                    });
                }
            } else {
                g.insert(spec.name.clone(), spec.clone());
            }
        }

        let phys = self.physical_name(spec);
        let existing_tables = self
            .conn()?
            .table_names()
            .execute()
            .await
            .map_err(|e| ProductOSStoreError::VectorStoreError(format!("list tables: {e}")))?;
        if existing_tables.contains(&phys) {
            return Ok(());
        }
        let schema = build_schema(spec.dim);
        self.conn()?
            .create_empty_table(&phys, schema)
            .execute()
            .await
            .map_err(|e| {
                ProductOSStoreError::VectorStoreError(format!("create table {phys}: {e}"))
            })?;
        Ok(())
    }

    async fn upsert(
        &self,
        collection: &str,
        batch: &[ChunkVectorRecord],
    ) -> Result<(), ProductOSStoreError> {
        if batch.is_empty() {
            return Ok(());
        }
        let (table, spec) = self.open_table(collection).await?;
        for rec in batch {
            if rec.vector.len() != spec.dim {
                return Err(ProductOSStoreError::VectorStoreError(format!(
                    "embedding dim {} does not match collection dim {}",
                    rec.vector.len(),
                    spec.dim
                )));
            }
        }
        let schema = build_schema(spec.dim);
        let rb = records_to_record_batch(&schema, spec.dim, batch)?;
        let reader: Box<dyn RecordBatchReader + Send> =
            Box::new(RecordBatchIterator::new(vec![Ok(rb)].into_iter(), schema));
        let mut merge = table.merge_insert(&[COL_CHUNK_ID]);
        merge.when_matched_update_all(None);
        merge.when_not_matched_insert_all();
        merge
            .execute(reader)
            .await
            .map_err(|e| ProductOSStoreError::VectorStoreError(format!("merge_insert: {e}")))?;
        self.upserted_chunks
            .fetch_add(batch.len(), Ordering::Relaxed);
        self.maybe_build_vector_index(collection, &table).await?;
        Ok(())
    }

    async fn delete_by_doc(
        &self,
        collection: &str,
        doc_id: &str,
    ) -> Result<(), ProductOSStoreError> {
        let (table, _spec) = self.open_table(collection).await?;
        let predicate = format!("{COL_DOC_ID} = '{}'", escape_sql(doc_id));
        table
            .delete(&predicate)
            .await
            .map_err(|e| ProductOSStoreError::VectorStoreError(format!("delete: {e}")))?;
        Ok(())
    }

    async fn search(
        &self,
        q: &DenseSearchQuery,
    ) -> Result<Vec<ScoredVectorRecord>, ProductOSStoreError> {
        let (table, spec) = self.open_table(&q.collection).await?;
        if q.embedding.len() != spec.dim {
            return Err(ProductOSStoreError::EmbedderMismatch {
                collection_model: spec.model_id.clone(),
                collection_dim: spec.dim,
                embedder_model: "<query>".into(),
                embedder_dim: q.embedding.len(),
            });
        }

        let mut vq = table
            .vector_search(q.embedding.clone())
            .map_err(|e| ProductOSStoreError::VectorStoreError(format!("vector_search: {e}")))?;
        if self.ann_index_built.read().contains(&q.collection) {
            vq = vq.nprobes(IVF_NPROBES);
        }
        vq = vq.limit(q.k.max(1));
        if let Some(sql) = q.filter_sql.as_deref() {
            if !sql.is_empty() {
                vq = vq.only_if(sql);
            }
        }
        let stream = vq
            .execute()
            .await
            .map_err(|e| ProductOSStoreError::VectorStoreError(format!("execute: {e}")))?;
        let batches: Vec<RecordBatch> = stream
            .try_collect()
            .await
            .map_err(|e| ProductOSStoreError::VectorStoreError(format!("collect: {e}")))?;
        record_batches_to_scored(&batches)
    }

    async fn get(
        &self,
        collection: &str,
        chunk_ids: &[String],
    ) -> Result<Vec<ChunkVectorRecord>, ProductOSStoreError> {
        if chunk_ids.is_empty() {
            return Ok(Vec::new());
        }
        let (table, _spec) = self.open_table(collection).await?;
        let mut clauses = String::new();
        for (i, id) in chunk_ids.iter().enumerate() {
            if i > 0 {
                clauses.push_str(", ");
            }
            clauses.push('\'');
            clauses.push_str(&escape_sql(id));
            clauses.push('\'');
        }
        let predicate = format!("{COL_CHUNK_ID} IN ({clauses})");
        let stream = table
            .query()
            .only_if(predicate)
            .limit(chunk_ids.len().max(1))
            .execute()
            .await
            .map_err(|e| ProductOSStoreError::VectorStoreError(format!("get execute: {e}")))?;
        let batches: Vec<RecordBatch> = stream
            .try_collect()
            .await
            .map_err(|e| ProductOSStoreError::VectorStoreError(format!("get collect: {e}")))?;
        let scored = record_batches_to_scored(&batches)?;
        Ok(scored.into_iter().map(|s| s.record).collect())
    }

    async fn list_by_doc(
        &self,
        collection: &str,
        doc_id: &str,
    ) -> Result<Vec<ChunkVectorRecord>, ProductOSStoreError> {
        let (table, _spec) = self.open_table(collection).await?;
        let predicate = format!("{COL_DOC_ID} = '{}'", escape_sql(doc_id));
        let stream = table
            .query()
            .only_if(predicate)
            .limit(10_000)
            .execute()
            .await
            .map_err(|e| ProductOSStoreError::VectorStoreError(format!("list_by_doc: {e}")))?;
        let batches: Vec<RecordBatch> = stream.try_collect().await.map_err(|e| {
            ProductOSStoreError::VectorStoreError(format!("list_by_doc collect: {e}"))
        })?;
        let mut records: Vec<ChunkVectorRecord> = record_batches_to_scored(&batches)?
            .into_iter()
            .map(|s| s.record)
            .collect();
        records.sort_by_key(|r| r.ord);
        Ok(records)
    }

    async fn list(&self, collection: &str) -> Result<Vec<ChunkVectorRecord>, ProductOSStoreError> {
        let (table, _spec) = self.open_table(collection).await?;
        let stream = table
            .query()
            .limit(1_000_000)
            .execute()
            .await
            .map_err(|e| ProductOSStoreError::VectorStoreError(format!("list: {e}")))?;
        let batches: Vec<RecordBatch> = stream
            .try_collect()
            .await
            .map_err(|e| ProductOSStoreError::VectorStoreError(format!("list collect: {e}")))?;
        let mut records: Vec<ChunkVectorRecord> = record_batches_to_scored(&batches)?
            .into_iter()
            .map(|s| s.record)
            .collect();
        records.sort_by(|a, b| {
            a.doc_id
                .cmp(&b.doc_id)
                .then_with(|| a.ord.cmp(&b.ord))
                .then_with(|| a.chunk_id.cmp(&b.chunk_id))
        });
        Ok(records)
    }
}

fn records_to_record_batch(
    schema: &SchemaRef,
    dim: usize,
    records: &[ChunkVectorRecord],
) -> Result<RecordBatch, ProductOSStoreError> {
    let n = records.len();
    let mut chunk_id = StringBuilder::with_capacity(n, n * 32);
    let mut doc_id = StringBuilder::with_capacity(n, n * 32);
    let mut parent = StringBuilder::with_capacity(n, n * 16);
    let mut order = UInt32Builder::with_capacity(n);
    let mut content_hash = StringBuilder::with_capacity(n, n * 32);
    let mut text = StringBuilder::with_capacity(n, n * 200);
    let mut vector = FixedSizeListBuilder::with_capacity(Float32Builder::new(), dim as i32, n);
    let mut source_id = StringBuilder::with_capacity(n, n * 16);
    let mut source_kind = StringBuilder::with_capacity(n, n * 16);
    let mut source_uri = StringBuilder::with_capacity(n, n * 64);
    let mut metadata_json = StringBuilder::with_capacity(n, n * 64);
    let mut span_start = UInt64Builder::with_capacity(n);
    let mut span_end = UInt64Builder::with_capacity(n);

    for rec in records {
        chunk_id.append_value(&rec.chunk_id);
        doc_id.append_value(&rec.doc_id);
        match &rec.parent_chunk_id {
            Some(p) => parent.append_value(p),
            None => parent.append_null(),
        }
        order.append_value(rec.ord);
        content_hash.append_value(&rec.content_hash);
        text.append_value(&rec.text);

        for v in &rec.vector {
            vector.values().append_value(*v);
        }
        vector.append(true);

        match &rec.source_id {
            Some(v) => source_id.append_value(v),
            None => source_id.append_null(),
        }
        match &rec.source_kind {
            Some(v) => source_kind.append_value(v),
            None => source_kind.append_null(),
        }
        match &rec.source_uri {
            Some(v) => source_uri.append_value(v),
            None => source_uri.append_null(),
        }
        metadata_json.append_value(&rec.metadata_json);

        match (rec.span_start, rec.span_end) {
            (Some(s), Some(e)) => {
                span_start.append_value(s);
                span_end.append_value(e);
            }
            _ => {
                span_start.append_null();
                span_end.append_null();
            }
        }
    }

    let arrays: Vec<Arc<dyn Array>> = vec![
        Arc::new(chunk_id.finish()),
        Arc::new(doc_id.finish()),
        Arc::new(parent.finish()),
        Arc::new(order.finish()),
        Arc::new(content_hash.finish()),
        Arc::new(text.finish()),
        Arc::new(vector.finish()),
        Arc::new(source_id.finish()),
        Arc::new(source_kind.finish()),
        Arc::new(source_uri.finish()),
        Arc::new(metadata_json.finish()),
        Arc::new(span_start.finish()),
        Arc::new(span_end.finish()),
    ];
    RecordBatch::try_new(schema.clone(), arrays)
        .map_err(|e| ProductOSStoreError::VectorStoreError(format!("record batch: {e}")))
}

fn record_batches_to_scored(
    batches: &[RecordBatch],
) -> Result<Vec<ScoredVectorRecord>, ProductOSStoreError> {
    use arrow_array::{cast::AsArray, types::Float32Type, FixedSizeListArray, Float32Array};

    let mut out: Vec<ScoredVectorRecord> = Vec::new();
    for rb in batches {
        let schema = rb.schema();
        let col_idx = |name: &str| {
            schema.index_of(name).map_err(|e| {
                ProductOSStoreError::VectorStoreError(format!("missing column {name}: {e}"))
            })
        };
        let chunk_id_col = rb.column(col_idx(COL_CHUNK_ID)?).as_string::<i32>();
        let doc_id_col = rb.column(col_idx(COL_DOC_ID)?).as_string::<i32>();
        let parent_col = rb.column(col_idx(COL_PARENT)?).as_string::<i32>();
        let order_col = rb
            .column(col_idx(COL_ORDER)?)
            .as_any()
            .downcast_ref::<arrow_array::UInt32Array>()
            .ok_or_else(|| {
                ProductOSStoreError::VectorStoreError("order column wrong type".into())
            })?;
        let content_hash_col = rb.column(col_idx(COL_CONTENT_HASH)?).as_string::<i32>();
        let text_col = rb.column(col_idx(COL_TEXT)?).as_string::<i32>();
        let vector_col = rb
            .column(col_idx(COL_VECTOR)?)
            .as_any()
            .downcast_ref::<FixedSizeListArray>()
            .ok_or_else(|| {
                ProductOSStoreError::VectorStoreError("vector column wrong type".into())
            })?;
        let source_id_col = rb.column(col_idx(COL_SOURCE_ID)?).as_string::<i32>();
        let source_kind_col = rb.column(col_idx(COL_SOURCE_KIND)?).as_string::<i32>();
        let source_uri_col = rb.column(col_idx(COL_SOURCE_URI)?).as_string::<i32>();
        let metadata_col = rb.column(col_idx(COL_METADATA_JSON)?).as_string::<i32>();
        let span_start_col = rb
            .column(col_idx(COL_SPAN_START)?)
            .as_any()
            .downcast_ref::<arrow_array::UInt64Array>()
            .ok_or_else(|| ProductOSStoreError::VectorStoreError("span_start wrong type".into()))?;
        let span_end_col = rb
            .column(col_idx(COL_SPAN_END)?)
            .as_any()
            .downcast_ref::<arrow_array::UInt64Array>()
            .ok_or_else(|| ProductOSStoreError::VectorStoreError("span_end wrong type".into()))?;
        let distance_col = schema.index_of("_distance").ok().map(|i| {
            rb.column(i)
                .as_any()
                .downcast_ref::<Float32Array>()
                .map(|a| a.clone())
                .unwrap_or_else(|| Float32Array::from(Vec::<f32>::new()))
        });

        for row in 0..rb.num_rows() {
            let parent_str = parent_col.value(row);
            let parent_chunk_id = if parent_col.is_null(row) || parent_str.is_empty() {
                None
            } else {
                Some(parent_str.to_string())
            };
            let v_row = vector_col.value(row);
            let v_f32 = v_row.as_primitive::<Float32Type>();
            let embedding: Vec<f32> = (0..v_f32.len()).map(|i| v_f32.value(i)).collect();

            let span_start = if span_start_col.is_null(row) {
                None
            } else {
                Some(span_start_col.value(row))
            };
            let span_end = if span_end_col.is_null(row) {
                None
            } else {
                Some(span_end_col.value(row))
            };

            let source_id = if source_id_col.is_null(row) {
                None
            } else {
                Some(source_id_col.value(row).to_string())
            };
            let source_kind = if source_kind_col.is_null(row) {
                None
            } else {
                Some(source_kind_col.value(row).to_string())
            };
            let source_uri = if source_uri_col.is_null(row) {
                None
            } else {
                Some(source_uri_col.value(row).to_string())
            };

            let record = ChunkVectorRecord {
                chunk_id: chunk_id_col.value(row).to_string(),
                doc_id: doc_id_col.value(row).to_string(),
                parent_chunk_id,
                ord: order_col.value(row),
                content_hash: content_hash_col.value(row).to_string(),
                text: text_col.value(row).to_string(),
                vector: embedding,
                source_id,
                source_kind,
                source_uri,
                metadata_json: metadata_col.value(row).to_string(),
                span_start,
                span_end,
            };

            let score = match distance_col.as_ref() {
                Some(arr) if row < arr.len() => 1.0 - arr.value(row),
                _ => 0.0,
            };
            out.push(ScoredVectorRecord { record, score });
        }
    }
    Ok(out)
}

fn escape_sql(s: &str) -> String {
    s.replace('\'', "''")
}

#[allow(dead_code)]
fn _unused_string_array(_: StringArray) {}
