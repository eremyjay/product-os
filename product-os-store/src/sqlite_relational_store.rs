//! SQLite Relational Store Implementation
//!
//! This module provides a SQLite-backed relational store implementation
//! using the [sqlx](https://docs.rs/sqlx) async database library.
//!
//! # Overview
//!
//! The SQLite store offers:
//!
//! - **Embedded Database**: No external server required
//! - **File-Based Storage**: Single file contains entire database
//! - **In-Memory Option**: Use `:memory:` for testing
//! - **ACID Transactions**: Full transaction support
//! - **Async Operations**: Non-blocking via sqlx
//!
//! # Use Cases
//!
//! - **Desktop Applications**: Local data storage without server
//! - **Testing**: In-memory database for fast, isolated tests
//! - **Embedded Systems**: Lightweight relational storage
//! - **Development**: Easy setup without database infrastructure
//!
//! # Connection Configuration
//!
//! Connection string format:
//! ```text
//! sqlite://path/to/database.db  # File-based
//! sqlite://:memory:             # In-memory
//! ```
//!
//! # Example
//!
//! ```ignore
//! use product_os_store::ProductOSSqliteRelationalStore;
//! use product_os_store::sqlx_extension::ProductOSRelationalStoreEngine;
//!
//! // File-based database
//! let config = RelationalStore {
//!     kind: RelationalKind::Sqlite,
//!     db_name: "myapp.db".to_string(),
//!     // ...
//! };
//!
//! let mut store = ProductOSSqliteRelationalStore::new(&config);
//! store.connect().await?;
//!
//! // Execute queries
//! let users: Vec<User> = store.get_all(&query).await?;
//!
//! store.disconnect().await?;
//! ```
//!
//! # In-Memory Testing
//!
//! ```ignore
//! let config = RelationalStore {
//!     kind: RelationalKind::Sqlite,
//!     db_name: ":memory:".to_string(),
//!     // ...
//! };
//! // Database exists only for the lifetime of the connection
//! ```
//!
//! # Feature Flag
//!
//! Requires `sqlx_sqlite_relational_store` and `sqlx-extension`:
//!
//! ```toml
//! [dependencies]
//! product-os-store = { version = "0.1.0", features = ["sqlx_sqlite_relational_store", "sqlx-extension"] }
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

use sqlx::sqlite::SqlitePoolOptions;
#[cfg(feature = "sqlx-extension")]
use sqlx::sqlite::SqliteRow;
#[cfg(feature = "sqlx-extension")]
use sqlx::{error::Error as SqlError, FromRow};
use sqlx::{Pool, Sqlite};

use crate::RelationalKind;

/// SQLite relational store using sqlx connection pool.
///
/// Provides async access to SQLite databases with type-safe query
/// building and execution. Supports both file-based and in-memory databases.
#[cfg(all(feature = "relational_store", feature = "sqlite_relational_store"))]
pub struct ProductOSSqliteRelationalStore<T: sqlx::Database> {
    /// SQLite connection string
    connection_string: String,
    /// Maximum number of connections held by this store instance.
    pool_size: u8,
    /// Connection pool (None until connected)
    connection_pool: Option<Pool<T>>,
}

#[cfg(all(feature = "relational_store", feature = "sqlite_relational_store"))]
impl<'a> ProductOSSqliteRelationalStore<sqlx::Sqlite> {
    pub fn new(config: &crate::RelationalStore) -> Self {
        let _kind = match config.kind {
            RelationalKind::Sqlite => "sqlite",
            _ => panic!("Relational store kind not currently supported"),
        };

        let db_name = config.db_name.to_owned();

        let kind = "sqlite";
        let connection_string = format!("{}://{}", kind, db_name);

        Self {
            connection_string,
            pool_size: config.pool_size.max(1),
            connection_pool: None,
        }
    }

    /// Helper method to get a reference to the connection pool or return an error
    pub(crate) fn pool(&self) -> Result<&Pool<Sqlite>, ProductOSStoreError> {
        self.connection_pool.as_ref().ok_or_else(|| {
            ProductOSStoreError::ConnectionError(
                "Connection pool not initialized. Call connect() first.".to_string(),
            )
        })
    }

    #[cfg(feature = "sqlx-extension")]
    pub async fn get_raw_as<R: 'a + for<'r> FromRow<'r, SqliteRow> + Send + Unpin>(
        &self,
        query: &str,
    ) -> Result<Vec<R>, ProductOSStoreError> {
        let pool = self.pool()?;
        let result = sqlx::query_as::<Sqlite, R>(crate::trusted_sql(query))
            .fetch_all(pool)
            .await;

        match result {
            Ok(r) => Ok(r),
            Err(e) => Err(ProductOSStoreError::from_sqlx(e)),
        }
    }

    #[cfg(feature = "sqlx-extension")]
    pub fn get_raw_as_sync<R: 'a + for<'r> FromRow<'r, SqliteRow> + Send + Unpin>(
        &'a self,
        query: &'a str,
    ) -> Result<BoxStream<'a, Result<R, SqlError>>, ProductOSStoreError> {
        let result = sqlx::query_as::<Sqlite, R>(crate::trusted_sql(query)).fetch(self.pool()?);

        Ok(result)
    }

    #[cfg(feature = "sqlx-extension")]
    pub async fn get_one_raw_as<R: for<'r> FromRow<'r, SqliteRow> + Send + Unpin>(
        &self,
        query: &str,
    ) -> Result<Option<R>, ProductOSStoreError> {
        let connection = self.pool()?;

        let result = sqlx::query_as(crate::trusted_sql(query))
            .fetch_optional(connection)
            .await;

        match result {
            Ok(r) => Ok(r),
            Err(e) => Err(ProductOSStoreError::from_sqlx(e)),
        }
    }

    #[cfg(feature = "sqlx-extension")]
    pub async fn get_all_raw_as<R: for<'r> FromRow<'r, SqliteRow> + Send + Unpin>(
        &self,
        query: &str,
    ) -> Result<Vec<R>, ProductOSStoreError> {
        let result = sqlx::query_as(crate::trusted_sql(query))
            .fetch_all(self.pool()?)
            .await;

        match result {
            Ok(r) => Ok(r),
            Err(e) => Err(ProductOSStoreError::from_sqlx(e)),
        }
    }

    #[cfg(feature = "sqlx-extension")]
    pub async fn get_one_as<R: for<'r> FromRow<'r, SqliteRow> + Send + Unpin>(
        &self,
        query: &Query,
    ) -> Result<Option<R>, ProductOSStoreError> {
        let qs = process_query_to_string(query, &ProductOSRelationalStorageType::Sqlite)?;
        self.get_one_raw_as(qs.as_str()).await
    }

    #[cfg(feature = "sqlx-extension")]
    #[allow(dead_code)]
    fn get_raw_sync(
        &'a self,
        query: &'a str,
    ) -> Result<BoxStream<'a, Result<SqliteRow, SqlError>>, ProductOSStoreError> {
        let result = sqlx::query(crate::trusted_sql(query)).fetch(self.pool()?);

        Ok(result)
    }

    #[cfg(feature = "sqlx-extension")]
    #[allow(dead_code)]
    fn execute_raw_sync<R: 'a + for<'r> FromRow<'r, SqliteRow> + Send + Unpin>(
        &'a self,
        query: &'a str,
    ) -> Result<BoxStream<'a, Result<R, SqlError>>, ProductOSStoreError> {
        let result = sqlx::query_as::<Sqlite, R>(crate::trusted_sql(query)).fetch(self.pool()?);

        Ok(result)
    }

    #[cfg(feature = "sqlx-extension")]
    #[allow(dead_code)]
    async fn get_all_as<R: for<'r> FromRow<'r, SqliteRow> + Send + Unpin>(
        &self,
        query: &Query,
    ) -> Result<Vec<R>, ProductOSStoreError> {
        let qs = process_query_to_string(query, &ProductOSRelationalStorageType::Sqlite)?;
        self.get_all_raw_as(qs.as_str()).await
    }
}

#[cfg(all(feature = "relational_store", feature = "sqlite_relational_store"))]
impl ProductOSRelationalStoreEngine for ProductOSSqliteRelationalStore<sqlx::Sqlite> {
    async fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        match SqlitePoolOptions::new()
            .max_connections(u32::from(self.pool_size))
            .connect(self.connection_string.as_str())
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
        let connection_pool = match SqlitePoolOptions::new()
            .max_connections(u32::from(self.pool_size))
            .connect_lazy(self.connection_string.as_str())
        {
            Ok(c) => c,
            Err(e) => {
                return Err(ProductOSStoreError::from_sqlx_at(e, "connect_lazy"));
            }
        };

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
        let result = sqlx::query(crate::trusted_sql(query))
            .fetch_all(self.pool()?)
            .await;

        match result {
            Ok(r) => {
                let mut result_relational = vec![];
                for row in r {
                    result_relational.push(RelationalRow::Sqlite(row))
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
        let result = sqlx::query(crate::trusted_sql(instruction))
            .execute(self.pool()?)
            .await;

        match result {
            Ok(r) => Ok(RelationalResult::Sqlite(r)),
            Err(e) => Err(ProductOSStoreError::from_sqlx(e)),
        }
    }

    async fn get_one_raw(&self, query: &str) -> Result<Option<RelationalRow>, ProductOSStoreError> {
        let connection = self.pool()?;

        let result = sqlx::query(crate::trusted_sql(query))
            .fetch_optional(connection)
            .await;

        match result {
            Ok(r) => {
                let res = match r {
                    Some(r) => Some(RelationalRow::Sqlite(r)),
                    None => None,
                };

                Ok(res)
            }
            Err(e) => Err(ProductOSStoreError::from_sqlx(e)),
        }
    }

    async fn get_all_raw(&self, query: &str) -> Result<Vec<RelationalRow>, ProductOSStoreError> {
        let result = sqlx::query(crate::trusted_sql(query))
            .fetch_all(self.pool()?)
            .await;

        match result {
            Ok(r) => {
                let mut result_relational = vec![];
                for row in r {
                    result_relational.push(RelationalRow::Sqlite(row))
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
                    results.push(RelationalResult::Sqlite(r));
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
                    results.push(RelationalResult::Sqlite(r));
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
                &ProductOSRelationalStorageType::Sqlite,
            ) {
                Ok(is) => instruction_strings.push(is),
                Err(e) => return Err(e),
            }
        }

        self.transaction_raw(instruction_strings.as_slice()).await
    }

    // Abstracted Activities
    // https://www.sqlitetutorial.net/sqlite-tutorial/

    #[cfg(feature = "sqlx-extension")]
    async fn get_one<IRO>(&self, query: &Query) -> Result<Option<IRO>, ProductOSStoreError>
    where
        IRO: FromStoreRow,
    {
        let qs = process_query_to_string(query, &ProductOSRelationalStorageType::Sqlite)?;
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
        let qs = process_query_to_string(query, &ProductOSRelationalStorageType::Sqlite)?;
        self.get_one_raw(qs.as_str()).await
    }

    #[cfg(feature = "sqlx-extension")]
    async fn get_all<IRO>(&self, query: &Query) -> Result<Vec<IRO>, ProductOSStoreError>
    where
        IRO: FromStoreRow,
    {
        let qs = process_query_to_string(query, &ProductOSRelationalStorageType::Sqlite)?;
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
        let qs = process_query_to_string(query, &ProductOSRelationalStorageType::Sqlite)?;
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
                    &ProductOSRelationalStorageType::Sqlite,
                )?;
                match self.get_one_raw(qs.as_str()).await {
                    Ok(res) => match res {
                        None => Ok(0),
                        Some(row) => match row {
                            RelationalRow::Sqlite(row) => match row.try_get::<i64, usize>(0) {
                                Ok(value) => Ok(value),
                                Err(e) => Err(ProductOSStoreError::QueryError(format!(
                                    "Error processing query: {:?}",
                                    e
                                ))),
                            },
                            #[cfg(feature = "postgres_relational_store")]
                            RelationalRow::Postgres(_) => Ok(0),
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
                    &ProductOSRelationalStorageType::Sqlite,
                )?;
                match self.get_one_raw(qs.as_str()).await {
                    Ok(res) => match res {
                        None => Ok(0),
                        Some(row) => match row {
                            RelationalRow::Sqlite(row) => match row.try_get::<i64, usize>(0) {
                                Ok(value) => Ok(value),
                                Err(e) => Err(ProductOSStoreError::QueryError(format!(
                                    "Error processing query: {:?}",
                                    e
                                ))),
                            },
                            #[cfg(feature = "postgres_relational_store")]
                            RelationalRow::Postgres(_) => Ok(0),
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
            process_instruction_to_string(instruction, &ProductOSRelationalStorageType::Sqlite)?;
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
                    &ProductOSRelationalStorageType::Sqlite,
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
                    &ProductOSRelationalStorageType::Sqlite,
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
                    &ProductOSRelationalStorageType::Sqlite,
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
                    &ProductOSRelationalStorageType::Sqlite,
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
                    &ProductOSRelationalStorageType::Sqlite,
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
                    &ProductOSRelationalStorageType::Sqlite,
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
                    &ProductOSRelationalStorageType::Sqlite,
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
            &ProductOSRelationalStorageType::Sqlite,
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
            &ProductOSRelationalStorageType::Sqlite,
        )?;

        match self.get_one_raw(query.as_str()).await {
            Ok(r) => match r {
                None => Err(ProductOSStoreError::ReadError(
                    "Unable to retrieve count".to_string(),
                )),
                Some(row) => match row {
                    RelationalRow::Sqlite(row) => match row.try_get::<i64, usize>(0) {
                        Ok(value) => Ok(value),
                        Err(e) => {
                            return Err(ProductOSStoreError::ReadError(format!(
                                "Error translating value: {:?}",
                                e
                            )))
                        }
                    },
                    #[cfg(feature = "postgres_relational_store")]
                    RelationalRow::Postgres(_) => Ok(0),
                    #[cfg(feature = "sqlx-extension")]
                    RelationalRow::Sink(_) => Ok(0),
                },
            },
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod observation_tests {
    use super::*;
    use crate::{ProductOSRelationalStorage, ProductOSRelationalStore};
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
    use std::{
        future::Future,
        pin::Pin,
        sync::Mutex,
        task::{Context, Poll, Waker},
    };

    #[derive(Default)]
    struct Capture(Mutex<Vec<(String, Vec<(String, String)>)>>);
    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
            event.validate().unwrap();
            product_os_log_trace::tracing::validate_policy_coverage(
                event.descriptor,
                product_os_log_trace::tracing::product_os_store_default_policy(
                    event.descriptor.code.as_str(),
                ),
                &[],
            )
            .unwrap();
            self.0.lock().unwrap().push((
                event.descriptor.code.as_str().into(),
                event
                    .fields
                    .iter()
                    .map(|field| {
                        (
                            field.key.into(),
                            match field.value {
                                FieldValue::Code(v) => v.into(),
                                FieldValue::Explanation(v) => v.as_str().into(),
                                FieldValue::DurationMs(v) => v.to_string(),
                                FieldValue::Count(v) => v.to_string(),
                                FieldValue::Bool(v) => v.to_string(),
                                FieldValue::CodeLocation(v) => {
                                    format!("{}:{}", v.component(), v.path())
                                }
                                _ => panic!("unexpected store field"),
                            },
                        )
                    })
                    .collect(),
            ));
            Ok(())
        }
    }
    fn config(kind: RelationalKind) -> crate::RelationalStore {
        crate::RelationalStore {
            enabled: true,
            kind,
            host: String::new(),
            port: 0,
            secure: false,
            db_name: ":memory:".into(),
            username: None,
            password: None,
            pool_size: 1,
            default_limit: 100,
            default_offset: 0,
            prefix: None,
            connection_url: None,
        }
    }
    fn pending_once<T>(future: Pin<&mut impl Future<Output = T>>) {
        assert!(matches!(
            future.poll(&mut Context::from_waker(Waker::noop())),
            Poll::Pending
        ));
    }
    fn assert_terminal(capture: &Capture, expected: &[(&str, &str)]) {
        let rows = capture.0.lock().unwrap();
        assert_eq!(rows.len(), expected.len(), "{rows:?}");
        for ((code, fields), (suffix, operation)) in rows.iter().zip(expected) {
            assert_eq!(code, &format!("product_os.store.operation.{suffix}"));
            assert!(fields.contains(&("operation".into(), (*operation).into())));
            if *suffix == "interrupted" {
                assert!(fields.contains(&("reason".into(), "future_dropped".into())));
                assert!(fields.contains(&("outcome".into(), "unconfirmed".into())));
                assert!(!fields.iter().any(|(key, _)| key == "rollback_outcome"));
            }
        }
        assert!(!format!("{rows:?}").contains("PRIVATE_"));
    }

    #[tokio::test]
    #[allow(deprecated)]
    async fn relational_counts_distinguish_commits_rollbacks_and_partial_batches() {
        let capture = Box::leak(Box::new(Capture::default()));
        let mut store = ProductOSRelationalStore::try_new(&config(RelationalKind::Sqlite)).unwrap();
        store.set_log_trace(LogTrace::from_static(capture));
        store.connect().await.unwrap();
        store
            .execute_raw("CREATE TABLE items (id INTEGER PRIMARY KEY)")
            .await
            .unwrap();
        capture.0.lock().unwrap().clear();

        let failing = vec![
            "INSERT INTO items VALUES (1)".into(),
            "INSERT INTO items VALUES (1)".into(),
            "INSERT INTO items VALUES (2)".into(),
        ];
        let error = store.transaction_raw(&failing).await.unwrap_err();
        assert!(matches!(
            error,
            ProductOSStoreError::TransactionError {
                rollback: None,
                progress: Some(crate::TransactionProgress {
                    statements_completed: 1,
                    rows_affected: 1
                }),
                ..
            }
        ));
        assert!(store
            .get_all_raw("SELECT id FROM items")
            .await
            .unwrap()
            .is_empty());
        let error = store.transaction_raw_legacy(&failing).await.unwrap_err();
        assert!(matches!(
            error,
            ProductOSStoreError::BatchError {
                progress: crate::TransactionProgress {
                    statements_completed: 1,
                    rows_affected: 1
                },
                ..
            }
        ));
        assert_eq!(
            store
                .get_all_raw("SELECT id FROM items")
                .await
                .unwrap()
                .len(),
            1
        );
        let successful = vec![
            "INSERT INTO items VALUES (2)".into(),
            "INSERT INTO items VALUES (3)".into(),
        ];
        store.transaction_raw(&successful).await.unwrap();
        store
            .execute_raw("UPDATE items SET id = id WHERE id = 3")
            .await
            .unwrap();
        assert!(store
            .get_one_raw("SELECT id FROM items WHERE id = 99")
            .await
            .unwrap()
            .is_none());

        let rows = capture.0.lock().unwrap();
        let has = |index: usize, key: &str, value: &str| {
            rows[index].1.iter().any(|(k, v)| k == key && v == value)
        };
        assert!(
            has(0, "statement_count", "3")
                && has(0, "statements_completed", "1")
                && has(0, "rows_affected", "1")
                && has(0, "rollback_outcome", "succeeded")
        );
        assert!(has(
            0,
            "code_location",
            "product-os-store:src/sqlite_relational_store.rs"
        ));
        assert!(has(1, "result_count", "0"));
        assert!(
            has(2, "statement_count", "3")
                && has(2, "statements_completed", "1")
                && has(2, "rows_affected", "1")
                && !rows[2].1.iter().any(|(k, _)| k == "rollback_outcome")
        );
        assert!(has(3, "result_count", "1"));
        assert!(
            has(4, "statement_count", "2")
                && has(4, "statements_completed", "2")
                && has(4, "rows_affected", "2")
        );
        assert!(has(5, "rows_affected", "1") && has(6, "result_count", "0"));
        assert!(!format!("{rows:?}").contains("INSERT INTO"));
    }

    #[tokio::test]
    async fn actual_sqlite_waiting_operations_report_drop_without_rollback_claims() {
        let capture = Box::leak(Box::new(Capture::default()));
        let mut store = ProductOSRelationalStore::try_new(&config(RelationalKind::Sqlite)).unwrap();
        store.set_log_trace(LogTrace::from_static(capture));
        store.connect().await.unwrap();
        let pool = match &store.store {
            ProductOSRelationalStorage::Sqlite(backend) => backend.pool().unwrap().clone(),
            _ => unreachable!(),
        };
        let held = pool.acquire().await.unwrap();
        capture.0.lock().unwrap().clear();
        // An unpolled operation has not entered the observed boundary.
        drop(store.get_raw("SELECT 'PRIVATE_UNPOLLED'"));
        assert!(capture.0.lock().unwrap().is_empty());
        let mut read = Box::pin(store.get_raw("SELECT 'PRIVATE_VALUE'"));
        pending_once(read.as_mut());
        drop(read);
        let mut write = Box::pin(store.execute_raw("CREATE TABLE PRIVATE_TABLE (id INTEGER)"));
        pending_once(write.as_mut());
        drop(write);
        let instructions = vec!["CREATE TABLE PRIVATE_TABLE (id INTEGER)".into()];
        let mut transaction = Box::pin(store.transaction_raw(&instructions));
        pending_once(transaction.as_mut());
        drop(transaction);
        let mut disconnect = Box::pin(store.disconnect());
        pending_once(disconnect.as_mut());
        drop(disconnect);
        assert_terminal(
            capture,
            &[
                ("interrupted", "read"),
                ("interrupted", "execute"),
                ("interrupted", "transaction"),
                ("interrupted", "disconnect"),
            ],
        );
        drop(held);
        pool.close().await;
    }

    #[tokio::test]
    #[allow(deprecated)]
    async fn all_direct_sink_relational_entry_points_emit_one_return() {
        let capture = Box::leak(Box::new(Capture::default()));
        let mut store = ProductOSRelationalStore::try_new(&config(RelationalKind::Sink)).unwrap();
        store.set_log_trace(LogTrace::from_static(capture));
        store.connect_sync().unwrap();
        store.connect().await.unwrap();
        let query = Query::QueryBasic(Fields::All, Table::Table("PRIVATE_TABLE".into()));
        let instruction = Instruction::Create("PRIVATE_TABLE".into(), None, None, None, None, None);
        store.get_one_raw("PRIVATE_SQL").await.unwrap();
        store.get_all_raw("PRIVATE_SQL").await.unwrap();
        store.get_raw("PRIVATE_SQL").await.unwrap();
        store.execute_raw("PRIVATE_SQL").await.unwrap();
        store
            .transaction_raw(&["PRIVATE_SQL".into()])
            .await
            .unwrap();
        store
            .transaction_raw_legacy(&["PRIVATE_SQL".into()])
            .await
            .unwrap();
        store.transaction(&[]).await.unwrap();
        store.get_one_specific(&query).await.unwrap();
        store.get_all_specific(&query).await.unwrap();
        store.count(&query, "PRIVATE_COLUMN").await.unwrap();
        store.execute(&instruction).await.unwrap();
        store.create(&instruction).await.unwrap();
        store.alter(&instruction).await.unwrap();
        store.drop(&instruction).await.unwrap();
        store.insert(&instruction).await.unwrap();
        store.update(&instruction).await.unwrap();
        store.upsert(&instruction).await.unwrap();
        store.delete(&instruction).await.unwrap();
        store.index(Some("PRIVATE_TABLE")).await.unwrap();
        store.total("PRIVATE_TABLE").await.unwrap();
        store.disconnect().await.unwrap();
        let operations = [
            "connect",
            "connect",
            "read",
            "read",
            "read",
            "execute",
            "transaction",
            "batch",
            "transaction",
            "read",
            "read",
            "count",
            "execute",
            "create",
            "alter",
            "drop",
            "insert",
            "update",
            "upsert",
            "delete",
            "index",
            "count",
            "disconnect",
        ];
        let expected: Vec<_> = operations.iter().map(|op| ("completed", *op)).collect();
        assert_terminal(capture, &expected);
        assert!(capture
            .0
            .lock()
            .unwrap()
            .iter()
            .all(|(_, fields)| fields.contains(&("backend_scope".into(), "none".into()))));
    }

    #[tokio::test]
    async fn typed_query_early_error_and_caller_mapping_error_are_terminal() {
        struct MappingFailure;
        impl crate::FromStoreRow for MappingFailure {
            fn from_store_row(_row: &crate::Row) -> Result<Self, ProductOSStoreError> {
                Err(ProductOSStoreError::BackendError {
                    kind: crate::StoreFailureKind::Decode,
                    stage: "caller_supplied_stage",
                    message: "PRIVATE_ROW_VALUE".into(),
                    location: None,
                })
            }
        }
        let capture = Box::leak(Box::new(Capture::default()));
        let mut store = ProductOSRelationalStore::try_new(&config(RelationalKind::Sqlite)).unwrap();
        store.set_log_trace(LogTrace::from_static(capture));
        store.connect().await.unwrap();
        let query = Query::QueryBasic(Fields::All, Table::Table("PRIVATE_TABLE".into()));
        capture.0.lock().unwrap().clear();
        assert!(store.get_one_specific(&query).await.is_err());
        assert_terminal(capture, &[("failed", "read")]);
        store
            .execute_raw("CREATE TABLE PRIVATE_TABLE (id INTEGER)")
            .await
            .unwrap();
        store
            .execute_raw("INSERT INTO PRIVATE_TABLE VALUES (1)")
            .await
            .unwrap();
        capture.0.lock().unwrap().clear();
        assert!(store.get_one::<MappingFailure>(&query).await.is_err());
        assert!(store.get_all::<MappingFailure>(&query).await.is_err());
        assert_terminal(
            capture,
            &[
                ("completed", "read"),
                ("failed", "decode_rows"),
                ("completed", "read"),
                ("failed", "decode_rows"),
            ],
        );
        let rows = capture.0.lock().unwrap();
        for (_, fields) in rows.iter().filter(|(code, _)| code.ends_with("failed")) {
            assert!(fields.contains(&("reason".into(), "decode_failed".into())));
            assert!(fields.contains(&("stage".into(), "row_mapping".into())));
        }
    }

    #[test]
    fn unwind_is_distinct_and_completion_disarms_before_consumer_panics() {
        let capture = Box::leak(Box::new(Capture::default()));
        let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _operation = crate::operation_observation::Operation::new(
                LogTrace::from_static(capture),
                "sqlite",
                "transaction",
            );
            panic!("PRIVATE_PANIC");
        }));
        assert!(unwind.is_err());
        assert_terminal(capture, &[("panicked", "transaction")]);
        struct PanicConsumer(Mutex<Vec<String>>);
        impl EventHook for PanicConsumer {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                self.0
                    .lock()
                    .unwrap()
                    .push(event.descriptor.code.as_str().into());
                panic!("test consumer panic");
            }
        }
        let hook = Box::leak(Box::new(PanicConsumer(Mutex::new(vec![]))));
        let unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut operation = crate::operation_observation::Operation::new(
                LogTrace::from_static(hook),
                "sink",
                "execute",
            );
            operation.finish(&Ok::<_, ProductOSStoreError>(()));
        }));
        assert!(unwind.is_err());
        assert_eq!(
            *hook.0.lock().unwrap(),
            vec!["product_os.store.operation.completed"]
        );
    }
}
