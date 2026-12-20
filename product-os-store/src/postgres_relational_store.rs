//! PostgreSQL Relational Store Implementation
//!
//! This module provides a PostgreSQL-backed relational store implementation
//! using the [sqlx](https://docs.rs/sqlx) async database library.
//!
//! # Overview
//!
//! The PostgreSQL store offers:
//!
//! - **Full SQL Support**: Complete query builder with JOINs, subqueries, CTEs
//! - **Type Safety**: Compile-time checked queries via sqlx
//! - **Connection Pooling**: Efficient connection management
//! - **Async Operations**: Non-blocking database operations
//! - **Transaction Support**: ACID transactions with rollback
//!
//! # PostgreSQL Features Supported
//!
//! - JSONB columns and operators
//! - UUID types
//! - Array types
//! - Range types
//! - Table partitioning/sharding
//! - Upsert (INSERT ... ON CONFLICT)
//!
//! # Connection Configuration
//!
//! Connection string format:
//! ```text
//! postgres://[user[:password]@]host[:port]/database
//! ```
//!
//! # Example
//!
//! ```ignore
//! use product_os_store::ProductOSPostgresRelationalStore;
//! use product_os_store::sqlx_extension::ProductOSRelationalStoreEngine;
//!
//! let config = RelationalStore {
//!     kind: RelationalKind::Postgres,
//!     host: "localhost".to_string(),
//!     port: 5432,
//!     db_name: "myapp".to_string(),
//!     username: Some("user".to_string()),
//!     password: Some("pass".to_string()),
//!     // ...
//! };
//!
//! let mut store = ProductOSPostgresRelationalStore::new(&config);
//! store.connect().await?;
//!
//! // Execute a query
//! let users: Vec<User> = store.get_all(&query).await?;
//!
//! // Execute an insert
//! store.insert(&instruction).await?;
//!
//! store.disconnect().await?;
//! ```
//!
//! # Feature Flag
//!
//! Requires `sqlx_postgres_relational_store` and `sqlx-extension`:
//!
//! ```toml
//! [dependencies]
//! product-os-store = { version = "0.1.0", features = ["sqlx_postgres_relational_store", "sqlx-extension"] }
//! ```

#[cfg(feature = "sqlx-extension")]
use futures::stream::BoxStream;

use crate::relational_store::*;
#[cfg(feature = "sqlx-extension")]
use crate::FromStoreRow;
use crate::{ProductOSRelationalStorageType, ProductOSRow, ProductOSStoreError};

use crate::sql_query_processing::{
    instruction_to_string, process_instruction_to_string, process_query_to_string, query_to_string,
};

#[cfg(feature = "sqlx-extension")]
use sqlx::postgres::PgRow;
#[cfg(test)]
use sqlx::postgres::PgSslMode;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
#[cfg(feature = "sqlx-extension")]
use sqlx::{error::Error as SqlError, FromRow};
use sqlx::{Pool, Postgres};

use crate::RelationalKind;

/// PostgreSQL relational store using sqlx connection pool.
///
/// Provides async access to PostgreSQL databases with type-safe query
/// building and execution.
#[cfg(all(feature = "relational_store", feature = "sql_relational_store"))]
pub struct ProductOSPostgresRelationalStore<T: sqlx::Database> {
    /// PostgreSQL connection string
    connection_string: String,
    /// Maximum number of connections held by this store instance.
    pool_size: u8,
    /// Permit an explicitly configured local test connection without TLS.
    allow_local_plaintext: bool,
    /// Connection pool (None until connected)
    connection_pool: Option<Pool<T>>,
}

#[cfg(all(feature = "relational_store", feature = "postgres_relational_store"))]
impl<'a> ProductOSPostgresRelationalStore<sqlx::Postgres> {
    pub fn new(config: &crate::RelationalStore) -> Self {
        let _kind = match config.kind {
            RelationalKind::Postgres => "postgres",
            _ => panic!("Relational store kind not currently supported"),
        };
        if let Some(connection_url) = config.connection_url.as_ref() {
            // The caller has already validated the scheme and ownership of
            // this URL. Retaining it verbatim preserves sqlx PostgreSQL TLS
            // and certificate settings instead of silently downgrading them
            // while reconstructing a URL from host/port fields.
            return Self {
                connection_string: connection_url.clone(),
                pool_size: config.pool_size.max(1),
                allow_local_plaintext: !config.secure,
                connection_pool: None,
            };
        }
        let host = config.host.to_owned();
        let port: u16 = config.port.to_owned();

        let db_name = config.db_name.to_owned();
        let username = config.username.to_owned();
        let password = config.password.to_owned();

        let kind = "postgres";
        let connection_address = format!("{}:{}/{}", host, port, db_name);

        let connection_string = match (&username, &password) {
            (Some(user), Some(pass)) => {
                format!("{}://{}:{}@{}", kind, user, pass, connection_address)
            }
            (Some(user), None) => format!("{}://{}@{}", kind, user, connection_address),
            (None, Some(pass)) => format!("{}://:{}@{}", kind, pass, connection_address),
            (None, None) => format!("{}://{}", kind, connection_address),
        };

        Self {
            connection_string,
            pool_size: config.pool_size.max(1),
            allow_local_plaintext: false,
            connection_pool: None,
        }
    }

    fn connect_options(
        &self,
        stage: &'static str,
    ) -> Result<PgConnectOptions, ProductOSStoreError> {
        crate::postgres_tls::connect_options(
            &self.connection_string,
            self.allow_local_plaintext,
            stage,
        )
    }

    /// Helper method to get a reference to the connection pool or return an error
    pub(crate) fn pool(&self) -> Result<&Pool<Postgres>, ProductOSStoreError> {
        self.connection_pool.as_ref().ok_or_else(|| {
            ProductOSStoreError::ConnectionError(
                "Connection pool not initialized. Call connect() first.".to_string(),
            )
        })
    }

    #[cfg(feature = "sqlx-extension")]
    pub async fn get_raw_as<R: 'a + for<'r> FromRow<'r, PgRow> + Send + Unpin>(
        &self,
        query: &str,
    ) -> Result<Vec<R>, ProductOSStoreError> {
        let pool = self.pool()?;
        let result = sqlx::query_as::<Postgres, R>(crate::trusted_sql(query))
            .fetch_all(pool)
            .await;

        match result {
            Ok(r) => Ok(r),
            Err(e) => Err(ProductOSStoreError::from_sqlx(e)),
        }
    }

    #[cfg(feature = "sqlx-extension")]
    pub fn get_raw_as_sync<R: 'a + for<'r> FromRow<'r, PgRow> + Send + Unpin>(
        &'a self,
        query: &'a str,
    ) -> Result<BoxStream<'a, Result<R, SqlError>>, ProductOSStoreError> {
        let pool = self.pool()?;
        let result = sqlx::query_as::<Postgres, R>(crate::trusted_sql(query)).fetch(pool);

        Ok(result)
    }

    #[cfg(feature = "sqlx-extension")]
    pub async fn get_one_raw_as<R: for<'r> FromRow<'r, PgRow> + Send + Unpin>(
        &self,
        query: &str,
    ) -> Result<Option<R>, ProductOSStoreError> {
        let pool = self.pool()?;
        let result = sqlx::query_as(crate::trusted_sql(query))
            .fetch_optional(pool)
            .await;

        match result {
            Ok(r) => Ok(r),
            Err(e) => Err(ProductOSStoreError::from_sqlx(e)),
        }
    }

    #[cfg(feature = "sqlx-extension")]
    pub async fn get_all_raw_as<R: for<'r> FromRow<'r, PgRow> + Send + Unpin>(
        &self,
        query: &str,
    ) -> Result<Vec<R>, ProductOSStoreError> {
        let pool = self.pool()?;
        let result = sqlx::query_as(crate::trusted_sql(query))
            .fetch_all(pool)
            .await;

        match result {
            Ok(r) => Ok(r),
            Err(e) => Err(ProductOSStoreError::from_sqlx(e)),
        }
    }

    #[cfg(feature = "sqlx-extension")]
    pub async fn get_one_as<R: for<'r> FromRow<'r, PgRow> + Send + Unpin>(
        &self,
        query: &Query,
    ) -> Result<Option<R>, ProductOSStoreError> {
        let qs = process_query_to_string(query, &ProductOSRelationalStorageType::Postgres)?;
        self.get_one_raw_as(qs.as_str()).await
    }

    #[cfg(feature = "sqlx-extension")]
    #[allow(dead_code)]
    fn get_raw_sync(
        &'a self,
        query: &'a str,
    ) -> Result<BoxStream<'a, Result<PgRow, SqlError>>, ProductOSStoreError> {
        let pool = self.pool()?;
        let result = sqlx::query(crate::trusted_sql(query)).fetch(pool);

        Ok(result)
    }

    #[cfg(feature = "sqlx-extension")]
    #[allow(dead_code)]
    fn execute_raw_sync<R: 'a + for<'r> FromRow<'r, PgRow> + Send + Unpin>(
        &'a self,
        query: &'a str,
    ) -> Result<BoxStream<'a, Result<R, SqlError>>, ProductOSStoreError> {
        let pool = self.pool()?;
        let result = sqlx::query_as::<Postgres, R>(crate::trusted_sql(query)).fetch(pool);

        Ok(result)
    }

    #[cfg(feature = "sqlx-extension")]
    #[allow(dead_code)]
    async fn get_all_as<R: for<'r> FromRow<'r, PgRow> + Send + Unpin>(
        &self,
        query: &Query,
    ) -> Result<Vec<R>, ProductOSStoreError> {
        let qs = process_query_to_string(query, &ProductOSRelationalStorageType::Postgres)?;
        self.get_all_raw_as(qs.as_str()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retains_an_explicit_postgres_url_with_tls_options() {
        let url = "postgres://relay:secret@db.example.test:5432/relay?sslmode=verify-full";
        let configuration = crate::RelationalStore {
            enabled: true,
            kind: RelationalKind::Postgres,
            host: "db.example.test".into(),
            port: 5432,
            secure: true,
            db_name: "relay".into(),
            username: Some("relay".into()),
            password: Some("secret".into()),
            pool_size: 1,
            default_limit: 1,
            default_offset: 0,
            prefix: None,
            connection_url: Some(url.into()),
        };
        let store = ProductOSPostgresRelationalStore::<sqlx::Postgres>::new(&configuration);
        assert_eq!(store.connection_string, url);
    }

    #[test]
    fn requires_verified_tls_except_for_explicit_loopback_plaintext() {
        let mut config = crate::RelationalStore {
            enabled: true,
            kind: RelationalKind::Postgres,
            host: "db.example.test".into(),
            port: 5432,
            secure: false,
            db_name: "test".into(),
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 1,
            default_offset: 0,
            prefix: None,
            connection_url: None,
        };
        for (url, secure, plaintext) in [
            ("postgres://db.example.test/test", false, false),
            (
                "postgres://db.example.test/test?sslmode=disable",
                false,
                false,
            ),
            (
                "postgres://db.example.test/test?sslmode=verify-ca",
                true,
                false,
            ),
            ("postgres://127.0.0.1/test?sslmode=disable", true, false),
            ("postgres://127.0.0.1/test", false, false),
            ("postgres://127.0.0.1/test?sslmode=disable", false, true),
        ] {
            config.secure = secure;
            config.connection_url = Some(url.into());
            let store = ProductOSPostgresRelationalStore::<sqlx::Postgres>::new(&config);
            let mode = store.connect_options("connect").unwrap().get_ssl_mode();
            assert!(if plaintext {
                matches!(mode, PgSslMode::Disable)
            } else {
                matches!(mode, PgSslMode::VerifyFull)
            });
        }
    }
}

#[cfg(all(feature = "relational_store", feature = "sql_relational_store"))]
impl ProductOSRelationalStoreEngine for ProductOSPostgresRelationalStore<sqlx::Postgres> {
    async fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        crate::ensure_quantum_tls_provider()?;
        let options = self.connect_options("connect")?;
        match PgPoolOptions::new()
            .max_connections(u32::from(self.pool_size))
            .connect_with(options)
            .await
        {
            Ok(c) => {
                self.connection_pool = Some(c);
                Ok(())
            }
            Err(e) => Err(ProductOSStoreError::from_sqlx_at(e, "connect")),
        }
    }

    fn connect_sync(&mut self) -> Result<(), ProductOSStoreError> {
        crate::ensure_quantum_tls_provider()?;
        let options = self.connect_options("connect_lazy")?;
        let connection_pool = PgPoolOptions::new()
            .max_connections(u32::from(self.pool_size))
            .connect_lazy_with(options);

        self.connection_pool = Some(connection_pool);
        Ok(())
    }

    async fn disconnect(&mut self) -> Result<(), ProductOSStoreError> {
        match &self.connection_pool {
            None => (),
            Some(pool) => pool.close().await,
        };

        Ok(())
    }

    // Raw activities
    async fn get_raw(&self, query: &str) -> Result<Vec<RelationalRow>, ProductOSStoreError> {
        let pool = self.pool()?;
        let result = sqlx::query(crate::trusted_sql(query)).fetch_all(pool).await;

        match result {
            Ok(r) => {
                let mut result_relational = vec![];
                for row in r {
                    result_relational.push(RelationalRow::Postgres(row))
                }

                Ok(result_relational)
            }
            Err(e) => Err(ProductOSStoreError::from_sqlx(e)),
        }
    }

    async fn execute_raw(
        &self,
        instruction: &str,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        let pool = self.pool()?;
        let result = sqlx::query(crate::trusted_sql(instruction))
            .execute(pool)
            .await;

        match result {
            Ok(r) => Ok(RelationalResult::Postgres(r)),
            Err(e) => Err(ProductOSStoreError::from_sqlx(e)),
        }
    }

    async fn get_one_raw(&self, query: &str) -> Result<Option<RelationalRow>, ProductOSStoreError> {
        let pool = self.pool()?;
        let result = sqlx::query(crate::trusted_sql(query))
            .fetch_optional(pool)
            .await;

        match result {
            Ok(r) => {
                let res = match r {
                    Some(r) => Some(RelationalRow::Postgres(r)),
                    None => None,
                };

                Ok(res)
            }
            Err(e) => Err(ProductOSStoreError::from_sqlx(e)),
        }
    }

    async fn get_all_raw(&self, query: &str) -> Result<Vec<RelationalRow>, ProductOSStoreError> {
        let pool = self.pool()?;
        let result = sqlx::query(crate::trusted_sql(query)).fetch_all(pool).await;

        match result {
            Ok(r) => {
                let mut result_relational = vec![];
                for row in r {
                    result_relational.push(RelationalRow::Postgres(row))
                }

                Ok(result_relational)
            }
            Err(e) => Err(ProductOSStoreError::from_sqlx(e)),
        }
    }

    async fn transaction_raw(
        &self,
        instructions: &[String],
    ) -> Result<Vec<RelationalResult>, ProductOSStoreError> {
        let pool = match self.connection_pool.as_ref() {
            None => {
                return Err(ProductOSStoreError::ConnectionError(String::from(
                    "Problem getting executor for transaction",
                )))
            }
            Some(e) => e,
        };

        let mut tx = pool
            .begin()
            .await
            .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "transaction_begin"))?;

        let mut results = vec![];
        let mut progress = crate::TransactionProgress::default();

        for instruction in instructions {
            match sqlx::query(crate::trusted_sql(instruction.as_str()))
                .execute(&mut *tx)
                .await
            {
                Ok(r) => {
                    progress.statements_completed = progress.statements_completed.saturating_add(1);
                    progress.rows_affected =
                        progress.rows_affected.saturating_add(r.rows_affected());
                    results.push(RelationalResult::Postgres(r));
                }
                Err(e) => {
                    let primary =
                        Box::new(ProductOSStoreError::from_sqlx_at(e, "transaction_execute"));
                    let rollback = tx.rollback().await.err().map(|error| {
                        Box::new(ProductOSStoreError::from_sqlx_at(
                            error,
                            "transaction_rollback",
                        ))
                    });
                    return Err(ProductOSStoreError::TransactionError {
                        primary,
                        rollback,
                        progress: Some(progress),
                    });
                }
            }
        }

        tx.commit()
            .await
            .map_err(|e| ProductOSStoreError::TransactionCommitError {
                primary: Box::new(ProductOSStoreError::from_sqlx_at(e, "transaction_commit")),
                progress,
            })?;

        Ok(results)
    }

    #[allow(deprecated)]
    async fn transaction_raw_legacy(
        &self,
        instructions: &[String],
    ) -> Result<Vec<RelationalResult>, ProductOSStoreError> {
        let executor = match self.connection_pool.as_ref() {
            None => {
                return Err(ProductOSStoreError::ConnectionError(String::from(
                    "Problem getting executor for transaction",
                )))
            }
            Some(e) => e,
        };

        let mut results = vec![];
        let mut progress = crate::TransactionProgress::default();

        for instruction in instructions {
            match sqlx::query(crate::trusted_sql(instruction.as_str()))
                .execute(executor)
                .await
            {
                Ok(r) => {
                    progress.statements_completed = progress.statements_completed.saturating_add(1);
                    progress.rows_affected =
                        progress.rows_affected.saturating_add(r.rows_affected());
                    results.push(RelationalResult::Postgres(r));
                }
                Err(e) => {
                    return Err(ProductOSStoreError::BatchError {
                        primary: Box::new(ProductOSStoreError::from_sqlx_at(e, "batch_execute")),
                        progress,
                    });
                }
            }
        }

        Ok(results)
    }

    async fn transaction(
        &self,
        instructions: &[Instruction],
    ) -> Result<Vec<RelationalResult>, ProductOSStoreError> {
        let mut instruction_strings = vec![];

        for instruction in instructions {
            match process_instruction_to_string(
                instruction,
                &ProductOSRelationalStorageType::Postgres,
            ) {
                Ok(is) => instruction_strings.push(is),
                Err(e) => return Err(e),
            }
        }

        self.transaction_raw(instruction_strings.as_slice()).await
    }

    // Abstracted Activities
    // https://www.postgresqltutorial.com/postgresql-tutorial/

    #[cfg(feature = "sqlx-extension")]
    async fn get_one<IRO>(&self, query: &Query) -> Result<Option<IRO>, ProductOSStoreError>
    where
        IRO: FromStoreRow,
    {
        let qs = process_query_to_string(query, &ProductOSRelationalStorageType::Postgres)?;
        match self.get_one_raw(qs.as_str()).await {
            Ok(res) => match res {
                None => Ok(None),
                Some(r) => Ok(Some(IRO::from_store_row(&r.into_store_row()?)?)),
            },
            Err(e) => Err(e),
        }
    }

    async fn get_one_specific(
        &self,
        query: &Query,
    ) -> Result<Option<RelationalRow>, ProductOSStoreError> {
        let qs = process_query_to_string(query, &ProductOSRelationalStorageType::Postgres)?;
        self.get_one_raw(qs.as_str()).await
    }

    #[cfg(feature = "sqlx-extension")]
    async fn get_all<IRO>(&self, query: &Query) -> Result<Vec<IRO>, ProductOSStoreError>
    where
        IRO: FromStoreRow,
    {
        let qs = process_query_to_string(query, &ProductOSRelationalStorageType::Postgres)?;
        match self.get_all_raw(qs.as_str()).await {
            Ok(res) => {
                let mut object_vector = vec![];

                for r in res {
                    object_vector.push(IRO::from_store_row(&r.into_store_row()?)?);
                }

                Ok(object_vector)
            }
            Err(e) => Err(e),
        }
    }

    async fn get_all_specific(
        &self,
        query: &Query,
    ) -> Result<Vec<RelationalRow>, ProductOSStoreError> {
        let qs = process_query_to_string(query, &ProductOSRelationalStorageType::Postgres)?;
        self.get_all_raw(qs.as_str()).await
    }

    async fn count(
        &self,
        query: &Query,
        identifier_name: &str,
    ) -> Result<i64, ProductOSStoreError> {
        let count_field = format!("COUNT({identifier_name})");
        match query {
            Query::QueryComplete(
                table,
                join,
                _,
                distinct,
                conditions,
                group_by,
                having,
                sort,
                _,
                into,
            ) => {
                let qs = query_to_string(
                    &Query::QueryComplete(
                        table.to_owned(),
                        join.to_owned(),
                        Some(Fields::SpecificString(vec![count_field])),
                        distinct.to_owned(),
                        conditions.to_owned(),
                        group_by.to_owned(),
                        having.to_owned(),
                        sort.to_owned(),
                        None,
                        into.to_owned(),
                    ),
                    &ProductOSRelationalStorageType::Postgres,
                )?;
                match self.get_one_raw(qs.as_str()).await {
                    Ok(res) => match res {
                        None => Ok(0),
                        Some(row) => match row {
                            RelationalRow::Postgres(row) => match row.try_get::<i64, usize>(0) {
                                Ok(value) => Ok(value),
                                Err(e) => Err(ProductOSStoreError::QueryError(format!(
                                    "Error processing query: {:?}",
                                    e
                                ))),
                            },
                            #[cfg(feature = "sqlite_relational_store")]
                            RelationalRow::Sqlite(_) => Ok(0),
                            #[cfg(feature = "sqlx-extension")]
                            RelationalRow::Sink(_) => Ok(0),
                        },
                    },
                    Err(e) => Err(ProductOSStoreError::QueryError(format!(
                        "Error with query: {:?}",
                        e
                    ))),
                }
            }
            Query::QueryBasic(_, table) => {
                let qs = query_to_string(
                    &Query::QueryComplete(
                        table.to_owned(),
                        None,
                        Some(Fields::SpecificString(vec![count_field])),
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                    ),
                    &ProductOSRelationalStorageType::Postgres,
                )?;
                match self.get_one_raw(qs.as_str()).await {
                    Ok(res) => match res {
                        None => Ok(0),
                        Some(row) => match row {
                            RelationalRow::Postgres(row) => match row.try_get::<i64, usize>(0) {
                                Ok(value) => Ok(value),
                                Err(e) => Err(ProductOSStoreError::QueryError(format!(
                                    "Error processing query: {:?}",
                                    e
                                ))),
                            },
                            #[cfg(feature = "sqlite_relational_store")]
                            RelationalRow::Sqlite(_) => Ok(0),
                            #[cfg(feature = "sqlx-extension")]
                            RelationalRow::Sink(_) => Ok(0),
                        },
                    },
                    Err(e) => Err(ProductOSStoreError::QueryError(format!(
                        "Error with query: {:?}",
                        e
                    ))),
                }
            }
            _ => {
                // tracing::error!("Not a valid query to execute: {:?}", query);
                Err(ProductOSStoreError::QueryError(format!(
                    "Not a valid query to execute: {:?}",
                    query
                )))
            }
        }
    }

    async fn execute(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        let is =
            process_instruction_to_string(instruction, &ProductOSRelationalStorageType::Postgres)?;
        self.execute_raw(is.as_str()).await
    }

    async fn create(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        match instruction {
            Instruction::Create(
                _table,   // Table name
                _columns, // Columns in format new column
                _target,
                _action,
                _query,
                _sharding, // Query selection for As
            ) => {
                let is = process_instruction_to_string(
                    instruction,
                    &ProductOSRelationalStorageType::Postgres,
                )?;
                self.execute_raw(is.as_str()).await
            }
            _ => Err(ProductOSStoreError::QueryError(
                "Not a valid instruction for this feature".to_string(),
            )),
        }
    }

    async fn alter(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        match instruction {
            Instruction::Alter(
                _table, // Table name
                _action,
                _sharding,
            ) => {
                let is = process_instruction_to_string(
                    instruction,
                    &ProductOSRelationalStorageType::Postgres,
                )?;
                self.execute_raw(is.as_str()).await
            }
            _ => Err(ProductOSStoreError::QueryError(
                "Not a valid instruction for this feature".to_string(),
            )),
        }
    }

    async fn drop(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        match instruction {
            Instruction::Drop(
                _table, // Table name
                _action,
            ) => {
                let is = process_instruction_to_string(
                    instruction,
                    &ProductOSRelationalStorageType::Postgres,
                )?;
                self.execute_raw(is.as_str()).await
            }
            _ => Err(ProductOSStoreError::QueryError(
                "Not a valid instruction for this feature".to_string(),
            )),
        }
    }

    async fn insert(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        match instruction {
            Instruction::Insert(_table, _columns, _values, _return_values) => {
                let is = process_instruction_to_string(
                    instruction,
                    &ProductOSRelationalStorageType::Postgres,
                )?;
                self.execute_raw(is.as_str()).await
            }
            _ => Err(ProductOSStoreError::QueryError(
                "Not a valid instruction for this feature".to_string(),
            )),
        }
    }

    async fn update(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        match instruction {
            Instruction::Update(
                _table,
                _columns,
                _values,
                _join_table,
                _conditions,
                _return_values,
            ) => {
                let is = process_instruction_to_string(
                    instruction,
                    &ProductOSRelationalStorageType::Postgres,
                )?;
                self.execute_raw(is.as_str()).await
            }
            _ => Err(ProductOSStoreError::QueryError(
                "Not a valid instruction for this feature".to_string(),
            )),
        }
    }

    async fn upsert(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        match instruction {
            Instruction::Upsert(_table, _columns, _values, _return_values, _target, _action) => {
                let is = process_instruction_to_string(
                    instruction,
                    &ProductOSRelationalStorageType::Postgres,
                )?;
                self.execute_raw(is.as_str()).await
            }
            _ => Err(ProductOSStoreError::QueryError(
                "Not a valid instruction for this feature".to_string(),
            )),
        }
    }

    async fn delete(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError> {
        match instruction {
            Instruction::Delete(_table, _join_table, _conditions, _return_values) => {
                let is = process_instruction_to_string(
                    instruction,
                    &ProductOSRelationalStorageType::Postgres,
                )?;
                self.execute_raw(is.as_str()).await
            }
            _ => Err(ProductOSStoreError::QueryError(
                "Not a valid instruction for this feature".to_string(),
            )),
        }
    }

    async fn index(&self, table: Option<&str>) -> Result<RelationalResult, ProductOSStoreError> {
        let context = match table {
            Some(table_name) => table_name,
            None => "",
        };

        let query = instruction_to_string(
            &Instruction::InstructionComplete(
                InstructionType::Index,
                context.to_string(),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            &ProductOSRelationalStorageType::Postgres,
        )?;

        self.execute_raw(query.as_str()).await
    }

    async fn total(&self, table: &str) -> Result<i64, ProductOSStoreError> {
        let query = instruction_to_string(
            &Instruction::InstructionComplete(
                InstructionType::Total,
                table.to_string(),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            ),
            &ProductOSRelationalStorageType::Postgres,
        )?;

        match self.get_one_raw(query.as_str()).await {
            Ok(r) => match r {
                None => Err(ProductOSStoreError::ReadError(
                    "Unable to retrieve count".to_string(),
                )),
                Some(row) => match row {
                    RelationalRow::Postgres(row) => match row.try_get::<i64, usize>(0) {
                        Ok(value) => Ok(value),
                        Err(e) => {
                            return Err(ProductOSStoreError::ReadError(format!(
                                "Error translating value: {:?}",
                                e
                            )))
                        }
                    },
                    #[cfg(feature = "sqlite_relational_store")]
                    RelationalRow::Sqlite(_) => Ok(0),
                    #[cfg(feature = "sqlx-extension")]
                    RelationalRow::Sink(_) => Ok(0),
                },
            },
            Err(e) => Err(e),
        }
    }
}
