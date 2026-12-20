//! PostgreSQL + pgvector-backed vector store engine.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::RwLock;
use pgvector::Vector;
use sha2::{Digest, Sha256};
use sqlx::postgres::{PgPool, PgPoolOptions, PgRow};
use sqlx::Row;

use crate::vector_store::{
    ChunkVectorRecord, CollectionMeta, DenseSearchQuery, ProductOSVectorStoreEngine,
    ScoredVectorRecord, VectorMetric,
};
use crate::{ProductOSStoreError, TransactionProgress, VectorStore};

const COL_CHUNK_ID: &str = "chunk_id";
const COL_DOC_ID: &str = "doc_id";
const COL_PARENT: &str = "parent_chunk_id";
const COL_ORDER: &str = "ord";
const COL_CONTENT_HASH: &str = "content_hash";
const COL_TEXT: &str = "text";
const COL_VECTOR: &str = "embedding";
const COL_SOURCE_ID: &str = "source_id";
const COL_SOURCE_KIND: &str = "source_kind";
const COL_SOURCE_URI: &str = "source_uri";
const COL_METADATA_JSON: &str = "metadata_json";
const COL_SPAN_START: &str = "span_start";
const COL_SPAN_END: &str = "span_end";

/// pgvector implementation of [`ProductOSVectorStoreEngine`].
pub struct ProductOSPgvectorVectorStore {
    pool: Option<PgPool>,
    database_url: String,
    specs: Arc<RwLock<HashMap<String, CollectionMeta>>>,
}

impl std::fmt::Debug for ProductOSPgvectorVectorStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProductOSPgvectorVectorStore")
            .field("connected", &self.pool.is_some())
            .finish_non_exhaustive()
    }
}

impl ProductOSPgvectorVectorStore {
    pub fn new(config: &VectorStore) -> Self {
        let database_url = if !config.database_url.is_empty() {
            config.database_url.clone()
        } else {
            config.path.clone()
        };
        Self {
            pool: None,
            database_url,
            specs: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    fn pool(&self) -> Result<&PgPool, ProductOSStoreError> {
        self.pool.as_ref().ok_or_else(|| {
            ProductOSStoreError::ConnectionError(
                "pgvector store not connected; call connect() first".into(),
            )
        })
    }

    fn physical_table(&self, spec: &CollectionMeta) -> String {
        physical_table_name(&spec.name, &spec.model_id, spec.dim, spec.metric)
    }

    fn spec_for(&self, collection: &str) -> Result<CollectionMeta, ProductOSStoreError> {
        self.specs.read().get(collection).cloned().ok_or_else(|| {
            ProductOSStoreError::VectorStoreError(format!(
                "collection {collection} not ensured; call ensure_collection first"
            ))
        })
    }

    async fn table_exists_in_transaction(
        tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        table: &str,
    ) -> Result<bool, ProductOSStoreError> {
        let row: (bool,) = sqlx::query_as(
            "SELECT EXISTS (
                SELECT 1 FROM information_schema.tables
                WHERE table_schema = 'public' AND table_name = $1
            )",
        )
        .bind(table)
        .fetch_one(&mut **tx)
        .await
        .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_table_exists"))?;
        Ok(row.0)
    }

    fn distance_expr(metric: VectorMetric) -> &'static str {
        match metric {
            VectorMetric::Cosine => "embedding <=> $1",
            VectorMetric::L2 => "embedding <-> $1",
            VectorMetric::Dot => "embedding <#> $1",
        }
    }

    fn score_from_distance(metric: VectorMetric, distance: f64) -> f32 {
        (match metric {
            VectorMetric::Cosine | VectorMetric::L2 => 1.0 - distance,
            VectorMetric::Dot => -distance,
        }) as f32
    }
}

fn physical_table_name(logical: &str, model_id: &str, dim: usize, metric: VectorMetric) -> String {
    let mut hasher = Sha256::new();
    hasher.update((logical.len() as u64).to_be_bytes());
    hasher.update(logical.as_bytes());
    hasher.update((model_id.len() as u64).to_be_bytes());
    hasher.update(model_id.as_bytes());
    hasher.update((dim as u64).to_be_bytes());
    let metric = metric_name(metric);
    hasher.update((metric.len() as u64).to_be_bytes());
    hasher.update(metric.as_bytes());
    let suffix: String = hasher
        .finalize()
        .iter()
        .take(24)
        .flat_map(|byte| {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            [
                HEX[(byte >> 4) as usize] as char,
                HEX[(byte & 0x0f) as usize] as char,
            ]
        })
        .collect();
    format!("semantic_vec_{suffix}")
}

fn metric_name(metric: VectorMetric) -> &'static str {
    match metric {
        VectorMetric::Cosine => "cosine",
        VectorMetric::L2 => "l2",
        VectorMetric::Dot => "dot",
    }
}

fn legacy_physical_table_name(logical: &str, model_id: &str, dim: usize) -> String {
    let sanitize = |value: &str| {
        value
            .chars()
            .map(|character| {
                if character.is_ascii_alphanumeric() {
                    character.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect::<String>()
    };
    format!(
        "semantic_vec_{}__{}__{}",
        sanitize(logical),
        sanitize(model_id),
        dim
    )
    .chars()
    .take(63)
    .collect()
}

fn row_to_record(row: &PgRow) -> Result<ChunkVectorRecord, ProductOSStoreError> {
    let embedding: Vector = row
        .try_get(COL_VECTOR)
        .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_row_decode"))?;
    Ok(ChunkVectorRecord {
        chunk_id: row.try_get(COL_CHUNK_ID).map_err(map_row_err)?,
        doc_id: row.try_get(COL_DOC_ID).map_err(map_row_err)?,
        parent_chunk_id: row.try_get(COL_PARENT).map_err(map_row_err)?,
        ord: row.try_get::<i32, _>(COL_ORDER).map_err(map_row_err)? as u32,
        content_hash: row.try_get(COL_CONTENT_HASH).map_err(map_row_err)?,
        text: row.try_get(COL_TEXT).map_err(map_row_err)?,
        vector: embedding.to_vec(),
        source_id: row.try_get(COL_SOURCE_ID).map_err(map_row_err)?,
        source_kind: row.try_get(COL_SOURCE_KIND).map_err(map_row_err)?,
        source_uri: row.try_get(COL_SOURCE_URI).map_err(map_row_err)?,
        metadata_json: row.try_get(COL_METADATA_JSON).map_err(map_row_err)?,
        span_start: row
            .try_get::<Option<i64>, _>(COL_SPAN_START)
            .map_err(map_row_err)?
            .map(|v| v as u64),
        span_end: row
            .try_get::<Option<i64>, _>(COL_SPAN_END)
            .map_err(map_row_err)?
            .map(|v| v as u64),
    })
}

fn map_row_err(e: sqlx::Error) -> ProductOSStoreError {
    ProductOSStoreError::from_sqlx_at(e, "pgvector_row_decode")
}

#[async_trait]
impl ProductOSVectorStoreEngine for ProductOSPgvectorVectorStore {
    fn kind(&self) -> &'static str {
        "pgvector"
    }

    async fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        if self.pool.is_some() {
            return Ok(());
        }
        if self.database_url.is_empty() {
            return Err(ProductOSStoreError::ConnectionError(
                "pgvector store requires database_url (or path) in config".into(),
            ));
        }
        crate::ensure_quantum_tls_provider()?;
        let options =
            crate::postgres_tls::connect_options(&self.database_url, false, "pgvector_connect")?;
        let pool = PgPoolOptions::new()
            .max_connections(5)
            .connect_with(options)
            .await
            .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_connect"))?;
        sqlx::query("CREATE EXTENSION IF NOT EXISTS vector")
            .execute(&pool)
            .await
            .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_extension"))?;
        self.pool = Some(pool);
        Ok(())
    }

    async fn ensure_collection(&self, spec: &CollectionMeta) -> Result<(), ProductOSStoreError> {
        {
            let g = self.specs.read();
            if let Some(existing) = g.get(&spec.name) {
                if existing.model_id != spec.model_id || existing.dim != spec.dim {
                    return Err(ProductOSStoreError::EmbedderMismatch {
                        collection_model: existing.model_id.clone(),
                        collection_dim: existing.dim,
                        embedder_model: spec.model_id.clone(),
                        embedder_dim: spec.dim,
                    });
                }
                if existing.metric != spec.metric {
                    return Err(ProductOSStoreError::VectorStoreError(
                        "collection metric cannot be changed after it is ensured".into(),
                    ));
                }
            }
        }

        let table = self.physical_table(spec);
        let legacy_table = legacy_physical_table_name(&spec.name, &spec.model_id, spec.dim);
        let dim = i64::try_from(spec.dim).map_err(|_| {
            ProductOSStoreError::VectorStoreError("collection dimension is too large".into())
        })?;

        sqlx::query(
            "CREATE TABLE IF NOT EXISTS public.product_os_store_pgvector_collection_registry (
                physical_table TEXT PRIMARY KEY,
                collection_name TEXT NOT NULL UNIQUE,
                model_id TEXT NOT NULL,
                dimension BIGINT NOT NULL CHECK (dimension > 0),
                metric TEXT NOT NULL
            )",
        )
        .execute(self.pool()?)
        .await
        .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_create_registry"))?;

        let mut tx = self
            .pool()?
            .begin()
            .await
            .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_collection_begin"))?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
            .bind(&table)
            .execute(&mut *tx)
            .await
            .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_collection_lock"))?;

        let registered = sqlx::query_as::<_, (String, String, i64, String)>(
            "SELECT collection_name, model_id, dimension, metric
             FROM public.product_os_store_pgvector_collection_registry
             WHERE physical_table = $1",
        )
        .bind(&table)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_collection_identity"))?;

        let metric = metric_name(spec.metric);
        if let Some((name, model_id, stored_dim, stored_metric)) = registered.as_ref() {
            if name != &spec.name
                || model_id != &spec.model_id
                || *stored_dim != dim
                || stored_metric != metric
            {
                return Err(ProductOSStoreError::VectorStoreError(
                    "pgvector table is registered to a different collection identity".into(),
                ));
            }
        } else {
            let registered_name = sqlx::query_as::<_, (String, String, i64, String)>(
                "SELECT physical_table, model_id, dimension, metric
                 FROM public.product_os_store_pgvector_collection_registry
                 WHERE collection_name = $1",
            )
            .bind(&spec.name)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_collection_identity"))?;
            if registered_name.is_some() {
                return Err(ProductOSStoreError::VectorStoreError(
                    "pgvector collection name is registered with a different specification".into(),
                ));
            }

            if Self::table_exists_in_transaction(&mut tx, &legacy_table).await? {
                return Err(ProductOSStoreError::VectorStoreError(format!(
                    "legacy pgvector table '{legacy_table}' requires an explicit migration"
                )));
            }
            if Self::table_exists_in_transaction(&mut tx, &table).await? {
                return Err(ProductOSStoreError::VectorStoreError(
                    "existing pgvector table has no verifiable collection identity".into(),
                ));
            }
        }

        let create = format!(
            r#"CREATE TABLE IF NOT EXISTS "{table}" (
                {COL_CHUNK_ID} TEXT PRIMARY KEY,
                {COL_DOC_ID} TEXT NOT NULL,
                {COL_PARENT} TEXT,
                {COL_ORDER} INTEGER NOT NULL,
                {COL_CONTENT_HASH} TEXT NOT NULL,
                {COL_TEXT} TEXT NOT NULL,
                {COL_VECTOR} vector({dim}) NOT NULL,
                {COL_SOURCE_ID} TEXT,
                {COL_SOURCE_KIND} TEXT,
                {COL_SOURCE_URI} TEXT,
                {COL_METADATA_JSON} TEXT NOT NULL DEFAULT '{{}}',
                {COL_SPAN_START} BIGINT,
                {COL_SPAN_END} BIGINT
            )"#,
            dim = spec.dim
        );
        sqlx::query(crate::trusted_sql(&create))
            .execute(&mut *tx)
            .await
            .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_create_table"))?;

        if registered.is_none() {
            sqlx::query(
                "INSERT INTO public.product_os_store_pgvector_collection_registry
                    (physical_table, collection_name, model_id, dimension, metric)
                 VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(&table)
            .bind(&spec.name)
            .bind(&spec.model_id)
            .bind(dim)
            .bind(metric)
            .execute(&mut *tx)
            .await
            .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_register_collection"))?;
        }

        let idx_doc = format!(
            r#"CREATE INDEX IF NOT EXISTS "{table}_doc_id_idx" ON "{table}" ({COL_DOC_ID})"#
        );
        sqlx::query(crate::trusted_sql(&idx_doc))
            .execute(&mut *tx)
            .await
            .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_create_doc_index"))?;

        let op = match spec.metric {
            VectorMetric::Cosine => "vector_cosine_ops",
            VectorMetric::L2 => "vector_l2_ops",
            VectorMetric::Dot => "vector_ip_ops",
        };
        let idx_vec = format!(
            r#"CREATE INDEX IF NOT EXISTS "{table}_embedding_idx"
               ON "{table}" USING hnsw ({COL_VECTOR} {op})"#
        );
        sqlx::query(crate::trusted_sql(&idx_vec))
            .execute(&mut *tx)
            .await
            .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_create_vector_index"))?;

        tx.commit()
            .await
            .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_collection_commit"))?;

        self.specs.write().insert(spec.name.clone(), spec.clone());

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
        let spec = self.spec_for(collection)?;
        let table = self.physical_table(&spec);
        for rec in batch {
            if rec.vector.len() != spec.dim {
                return Err(ProductOSStoreError::VectorStoreError(format!(
                    "vector dim {} != collection dim {}",
                    rec.vector.len(),
                    spec.dim
                )));
            }
        }
        let pool = self.pool()?;
        let mut progress = TransactionProgress::default();
        for rec in batch {
            let embedding = Vector::from(rec.vector.clone());
            let result = sqlx::query(sqlx::AssertSqlSafe(format!(
                r#"INSERT INTO "{table}" (
                    {COL_CHUNK_ID}, {COL_DOC_ID}, {COL_PARENT}, {COL_ORDER},
                    {COL_CONTENT_HASH}, {COL_TEXT}, {COL_VECTOR},
                    {COL_SOURCE_ID}, {COL_SOURCE_KIND}, {COL_SOURCE_URI},
                    {COL_METADATA_JSON}, {COL_SPAN_START}, {COL_SPAN_END}
                ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)
                ON CONFLICT ({COL_CHUNK_ID}) DO UPDATE SET
                    {COL_DOC_ID} = EXCLUDED.{COL_DOC_ID},
                    {COL_PARENT} = EXCLUDED.{COL_PARENT},
                    {COL_ORDER} = EXCLUDED.{COL_ORDER},
                    {COL_CONTENT_HASH} = EXCLUDED.{COL_CONTENT_HASH},
                    {COL_TEXT} = EXCLUDED.{COL_TEXT},
                    {COL_VECTOR} = EXCLUDED.{COL_VECTOR},
                    {COL_SOURCE_ID} = EXCLUDED.{COL_SOURCE_ID},
                    {COL_SOURCE_KIND} = EXCLUDED.{COL_SOURCE_KIND},
                    {COL_SOURCE_URI} = EXCLUDED.{COL_SOURCE_URI},
                    {COL_METADATA_JSON} = EXCLUDED.{COL_METADATA_JSON},
                    {COL_SPAN_START} = EXCLUDED.{COL_SPAN_START},
                    {COL_SPAN_END} = EXCLUDED.{COL_SPAN_END}"#
            )))
            .bind(&rec.chunk_id)
            .bind(&rec.doc_id)
            .bind(&rec.parent_chunk_id)
            .bind(rec.ord as i32)
            .bind(&rec.content_hash)
            .bind(&rec.text)
            .bind(embedding)
            .bind(&rec.source_id)
            .bind(&rec.source_kind)
            .bind(&rec.source_uri)
            .bind(&rec.metadata_json)
            .bind(rec.span_start.map(|v| v as i64))
            .bind(rec.span_end.map(|v| v as i64))
            .execute(pool)
            .await
            .map_err(|error| {
                let primary = ProductOSStoreError::from_sqlx_at(error, "pgvector_upsert");
                if progress.statements_completed == 0 {
                    primary
                } else {
                    ProductOSStoreError::BatchError {
                        primary: Box::new(primary),
                        progress,
                    }
                }
            })?;
            progress.statements_completed = progress.statements_completed.saturating_add(1);
            progress.rows_affected = progress
                .rows_affected
                .saturating_add(result.rows_affected());
        }
        Ok(())
    }

    async fn delete_by_doc(
        &self,
        collection: &str,
        doc_id: &str,
    ) -> Result<(), ProductOSStoreError> {
        let spec = self.spec_for(collection)?;
        let table = self.physical_table(&spec);
        sqlx::query(sqlx::AssertSqlSafe(format!(
            r#"DELETE FROM "{table}" WHERE {COL_DOC_ID} = $1"#
        )))
        .bind(doc_id)
        .execute(self.pool()?)
        .await
        .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_delete"))?;
        Ok(())
    }

    async fn search(
        &self,
        q: &DenseSearchQuery,
    ) -> Result<Vec<ScoredVectorRecord>, ProductOSStoreError> {
        let spec = self.spec_for(&q.collection)?;
        if q.embedding.len() != spec.dim {
            return Err(ProductOSStoreError::EmbedderMismatch {
                collection_model: spec.model_id.clone(),
                collection_dim: spec.dim,
                embedder_model: "<query>".into(),
                embedder_dim: q.embedding.len(),
            });
        }
        let table = self.physical_table(&spec);
        let distance = Self::distance_expr(spec.metric);
        let mut sql = format!(r#"SELECT *, {distance} AS distance FROM "{table}""#);
        if let Some(filter) = q.filter_sql.as_deref() {
            if !filter.is_empty() {
                sql.push_str(" WHERE ");
                sql.push_str(filter);
            }
        }
        sql.push_str(&format!(" ORDER BY {distance} LIMIT "));
        sql.push_str(&(q.k.max(1) as i64).to_string());

        let query_vec = Vector::from(q.embedding.clone());
        let rows = sqlx::query(crate::trusted_sql(&sql))
            .bind(query_vec)
            .fetch_all(self.pool()?)
            .await
            .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_search"))?;

        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            // PostgreSQL's pgvector distance operators return double precision.
            let distance: f64 = row
                .try_get("distance")
                .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_distance_decode"))?;
            let record = row_to_record(&row)?;
            let score = Self::score_from_distance(spec.metric, distance);
            out.push(ScoredVectorRecord { record, score });
        }
        Ok(out)
    }

    async fn get(
        &self,
        collection: &str,
        chunk_ids: &[String],
    ) -> Result<Vec<ChunkVectorRecord>, ProductOSStoreError> {
        if chunk_ids.is_empty() {
            return Ok(Vec::new());
        }
        let spec = self.spec_for(collection)?;
        let table = self.physical_table(&spec);
        let sql = format!(r#"SELECT * FROM "{table}" WHERE {COL_CHUNK_ID} = ANY($1)"#);
        let rows = sqlx::query(crate::trusted_sql(&sql))
            .bind(chunk_ids)
            .fetch_all(self.pool()?)
            .await
            .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "pgvector_get"))?;
        rows.iter().map(row_to_record).collect()
    }
}
