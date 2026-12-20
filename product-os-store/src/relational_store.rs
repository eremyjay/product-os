//! Relational Store Types and Traits
//!
//! This module provides the core types and traits for working with relational databases
//! (PostgreSQL, SQLite). It includes a type-safe query builder, DDL/DML instruction
//! builders, and database-agnostic row handling.
//!
//! # Overview
//!
//! The relational store module provides:
//!
//! - **Query Builder**: Type-safe SQL SELECT query construction
//! - **Instruction Builder**: Type-safe DDL (CREATE, ALTER, DROP) and DML (INSERT, UPDATE, DELETE)
//! - **Row Abstraction**: Database-agnostic row and column types
//! - **Engine Trait**: Interface for relational store implementations
//!
//! # Query Builder Example
//!
//! ```ignore
//! use product_os_store::{Query, Fields, Table, Expression, SortOrder, Fetch};
//!
//! // Simple query: SELECT * FROM users
//! let query = Query::QueryBasic(Fields::All, Table::Table("users".to_string()));
//!
//! // Complex query with conditions, sorting, and pagination
//! let query = Query::QueryComplete(
//!     Table::Table("users".to_string()),
//!     None, // no join
//!     Some(Fields::SpecificString(vec!["id".to_string(), "name".to_string(), "email".to_string()])),
//!     None, // no distinct
//!     Some(Expression::And(
//!         Box::new(Expression::EqualTo("status".to_string(), "active".to_string())),
//!         Box::new(Expression::GreaterThan("age".to_string(), "18".to_string())),
//!     )),
//!     None, // no group by
//!     None, // no having
//!     Some(vec![("created_at".to_string(), SortOrder::DESC)]),
//!     Some(Fetch::CountWithOffset(10, 0)), // LIMIT 10 OFFSET 0
//!     None, // no INTO
//! );
//! ```
//!
//! # Instruction Builder Example
//!
//! ```ignore
//! use product_os_store::{Instruction, Fields, Value, Expression};
//!
//! // INSERT INTO users (name, email) VALUES ('John', 'john@example.com')
//! let insert = Instruction::Insert(
//!     "users".to_string(),
//!     Fields::SpecificString(vec!["name".to_string(), "email".to_string()]),
//!     vec![Value::String("John".to_string()), Value::String("john@example.com".to_string())],
//!     None,
//! );
//!
//! // UPDATE users SET name = 'Jane' WHERE id = 1
//! let update = Instruction::Update(
//!     "users".to_string(),
//!     Fields::SpecificString(vec!["name".to_string()]),
//!     vec![Value::String("Jane".to_string())],
//!     None,
//!     Expression::EqualTo("id".to_string(), "1".to_string()),
//!     None,
//! );
//! ```
//!
//! # SQL Injection Protection
//!
//! The query builder provides protection against SQL injection by:
//! - Validating table and column names
//! - Properly escaping string values
//! - Using parameterized queries where supported
//!
//! # References
//!
//! - [PostgreSQL Data Types](https://www.postgresql.org/docs/current/datatype.html)
//! - [sqlx PostgreSQL Types](https://docs.rs/sqlx/latest/sqlx/postgres/types/index.html)

#[cfg(any(
    feature = "postgres_relational_store",
    feature = "sqlite_relational_store"
))]
use crate::DbValue;
use crate::ProductOSStoreError;
use crate::Row as StoreRow;
use chrono::{DateTime, Utc};

#[cfg(any(
    feature = "postgres_relational_store",
    feature = "sqlite_relational_store"
))]
#[allow(unused_imports)]
use sqlx::{error::Error as SqlError, Column, Row};

/// Trait for objects that can be stored in and retrieved from relational databases.
///
/// Implement this trait on your domain objects to enable automatic query generation
/// and row mapping. This is typically done using the `product-os-store-macros` crate.
///
/// # Example
///
/// ```ignore
/// use product_os_store::{ProductOSRelationalObject, Query, Fields, Expression, Instruction};
///
/// #[derive(Default)]
/// struct User {
///     id: i32,
///     name: String,
///     email: String,
/// }
///
/// impl ProductOSRelationalObject for User {
///     fn relational_test(&self) {
///         // Test implementation
///     }
///     
///     fn relational_query_all() -> Query {
///         Query::QueryBasic(Fields::All, Table::Table("users".to_string()))
///     }
///     
///     // ... implement other methods
/// }
/// ```
pub trait ProductOSRelationalObject {
    /// Test method for verifying the implementation.
    fn relational_test(&self);

    /// Creates a basic query with specified fields and optional conditions.
    ///
    /// # Arguments
    ///
    /// * `fields` - The fields to select
    /// * `conditions` - Optional WHERE clause conditions
    fn relational_query_basic(fields: Fields, conditions: Option<Expression>) -> Query;

    /// Creates a query with grouping, sorting, and pagination options.
    ///
    /// # Arguments
    ///
    /// * `fields` - The fields to select
    /// * `conditions` - Optional WHERE clause conditions
    /// * `group_by` - Optional GROUP BY columns
    /// * `sort_by` - Optional ORDER BY columns with sort direction
    /// * `fetch` - Optional LIMIT/OFFSET
    fn relational_query(
        fields: Fields,
        conditions: Option<Expression>,
        group_by: Option<Vec<String>>,
        sort_by: Option<Vec<(String, SortOrder)>>,
        fetch: Option<Fetch>,
    ) -> Query;

    /// Creates an advanced query with JOIN support.
    ///
    /// # Arguments
    ///
    /// * `fields` - The fields to select
    /// * `join` - Optional JOIN clause
    /// * `conditions` - Optional WHERE clause conditions
    /// * `group_by` - Optional GROUP BY columns
    /// * `sort_by` - Optional ORDER BY columns with sort direction
    /// * `fetch` - Optional LIMIT/OFFSET
    fn relational_query_advanced(
        fields: Fields,
        join: Option<Join>,
        conditions: Option<Expression>,
        group_by: Option<Vec<String>>,
        sort_by: Option<Vec<(String, SortOrder)>>,
        fetch: Option<Fetch>,
    ) -> Query;

    /// Creates a query that selects all columns from the object's table.
    fn relational_query_all() -> Query;

    /// Creates a CREATE TABLE instruction for this object's table.
    ///
    /// # Arguments
    ///
    /// * `target` - Optional conflict handling target
    /// * `actions` - Optional actions for conflict handling or constraints
    /// * `sharding` - Optional sharding/partitioning configuration
    fn relational_create(
        &self,
        target: Option<Target>,
        actions: Option<Vec<Action>>,
        sharding: Option<Sharding>,
    ) -> Instruction;

    /// Creates an ALTER TABLE instruction.
    ///
    /// # Arguments
    ///
    /// * `action` - The alteration to perform
    /// * `sharding` - Optional sharding changes
    fn relational_alter(&self, action: Option<Action>, sharding: Option<Sharding>) -> Instruction;

    /// Creates a DROP TABLE instruction.
    ///
    /// # Arguments
    ///
    /// * `action` - Optional drop behavior (CASCADE, RESTRICT, etc.)
    fn relational_drop(&self, action: Option<Action>) -> Instruction;

    /// Creates an INSERT instruction for this object.
    fn relational_insert(&self) -> Instruction;

    /// Creates an UPDATE instruction for this object.
    ///
    /// # Arguments
    ///
    /// * `conditions` - WHERE clause to identify rows to update
    /// * `join` - Optional JOIN for complex updates
    fn relational_update(&self, conditions: Expression, join: Option<Table>) -> Instruction;

    /// Creates a custom UPDATE instruction with specific fields and values.
    ///
    /// # Arguments
    ///
    /// * `fields` - The fields to update
    /// * `field_values` - The new values for the fields
    /// * `conditions` - WHERE clause to identify rows to update
    /// * `join` - Optional JOIN for complex updates
    fn relational_update_custom(
        fields: Fields,
        field_values: Vec<Value>,
        conditions: Expression,
        join: Option<Table>,
    ) -> Instruction;

    /// Creates a DELETE instruction.
    ///
    /// # Arguments
    ///
    /// * `conditions` - WHERE clause to identify rows to delete
    /// * `join` - Optional JOIN for complex deletes
    fn relational_delete(conditions: Expression, join: Option<Table>) -> Instruction;

    /// Creates an UPSERT (INSERT ... ON CONFLICT) instruction.
    ///
    /// # Arguments
    ///
    /// * `target` - The conflict target (column or constraint)
    /// * `action` - The action to take on conflict
    fn relational_upsert(&self, target: Target, action: Action) -> Instruction;
}

/// Errors that can occur when working with relational data.
#[derive(Debug)]
#[cfg(feature = "sqlx-extension")]
pub enum RelationalError {
    /// Error occurred while decoding a column value.
    DecodeError,
    /// Generic relational error with a message.
    Generic(String),
}

/// A database row that abstracts over different database backends.
///
/// This enum allows code to work with rows from PostgreSQL, SQLite, or the Sink
/// backend without knowing which specific database is being used.
///
/// # Example
///
/// ```ignore
/// fn process_row(row: RelationalRow) {
///     for column in row.columns() {
///         println!("Column: {} = {:?}", column.name(), column.type_str());
///     }
/// }
/// ```
pub enum RelationalRow {
    /// A PostgreSQL row (requires `postgres_relational_store` feature).
    #[cfg(feature = "postgres_relational_store")]
    Postgres(sqlx::postgres::PgRow),
    /// A SQLite row (requires `sqlite_relational_store` feature).
    #[cfg(feature = "sqlite_relational_store")]
    Sqlite(sqlx::sqlite::SqliteRow),
    /// A no-op row for testing.
    #[cfg(feature = "sqlx-extension")]
    Sink(()),
}

impl RelationalRow {
    /// Converts a driver row into the owned public row representation.
    ///
    /// This remains crate-internal during the v0.1 migration; callers receive
    /// [`StoreRow`] from the unified store and never observe SQLx row types.
    pub(crate) fn into_store_row(self) -> Result<StoreRow, ProductOSStoreError> {
        match self {
            #[cfg(feature = "postgres_relational_store")]
            RelationalRow::Postgres(row) => {
                use sqlx::{Column, Row as _, ValueRef};
                let mut values = Vec::new();
                for (index, column) in row.columns().iter().enumerate() {
                    let raw = row
                        .try_get_raw(index)
                        .map_err(|error| ProductOSStoreError::from_sqlx_at(error, "row_decode"))?;
                    let value = if raw.is_null() {
                        DbValue::Null
                    } else if let Ok(value) = row.try_get::<i16, _>(index) {
                        DbValue::I64(i64::from(value))
                    } else if let Ok(value) = row.try_get::<i32, _>(index) {
                        DbValue::I64(i64::from(value))
                    } else if let Ok(value) = row.try_get::<i64, _>(index) {
                        DbValue::I64(value)
                    } else if <bigdecimal::BigDecimal as sqlx::Type<sqlx::Postgres>>::compatible(
                        column.type_info(),
                    ) {
                        DbValue::Decimal(row.try_get::<bigdecimal::BigDecimal, _>(index).map_err(
                            |error| ProductOSStoreError::from_sqlx_at(error, "row_decode"),
                        )?)
                    } else if let Ok(value) = row.try_get::<f64, _>(index) {
                        DbValue::F64(value)
                    } else if let Ok(value) = row.try_get::<bool, _>(index) {
                        DbValue::Bool(value)
                    } else if let Ok(value) = row.try_get::<uuid::Uuid, _>(index) {
                        DbValue::Uuid(value)
                    } else if let Ok(value) = row.try_get::<DateTime<Utc>, _>(index) {
                        DbValue::Timestamp(value)
                    } else if let Ok(value) = row.try_get::<chrono::NaiveDateTime, _>(index) {
                        DbValue::Timestamp(value.and_utc())
                    } else if let Ok(value) = row.try_get::<serde_json::Value, _>(index) {
                        DbValue::Json(value)
                    } else if let Ok(value) = row.try_get::<String, _>(index) {
                        DbValue::Text(value)
                    } else {
                        DbValue::Bytes(row.try_get::<Vec<u8>, _>(index).map_err(|error| {
                            ProductOSStoreError::from_sqlx_at(error, "row_decode")
                        })?)
                    };
                    values.push((column.name().to_owned(), value));
                }
                Ok(StoreRow::new(values))
            }
            #[cfg(feature = "sqlite_relational_store")]
            RelationalRow::Sqlite(row) => {
                use sqlx::{Column, Row as _, ValueRef};
                let mut values = Vec::new();
                for (index, column) in row.columns().iter().enumerate() {
                    let raw = row
                        .try_get_raw(index)
                        .map_err(|error| ProductOSStoreError::from_sqlx_at(error, "row_decode"))?;
                    let value = if raw.is_null() {
                        DbValue::Null
                    } else if let Ok(value) = row.try_get::<i64, _>(index) {
                        DbValue::I64(value)
                    } else if let Ok(value) = row.try_get::<f64, _>(index) {
                        DbValue::F64(value)
                    } else if let Ok(value) = row.try_get::<bool, _>(index) {
                        DbValue::Bool(value)
                    } else if let Ok(value) = row.try_get::<String, _>(index) {
                        DbValue::Text(value)
                    } else {
                        DbValue::Bytes(row.try_get::<Vec<u8>, _>(index).map_err(|error| {
                            ProductOSStoreError::from_sqlx_at(error, "row_decode")
                        })?)
                    };
                    values.push((column.name().to_owned(), value));
                }
                Ok(StoreRow::new(values))
            }
            #[cfg(feature = "sqlx-extension")]
            RelationalRow::Sink(_) => Ok(StoreRow::default()),
        }
    }
    /// Returns the columns in this row.
    ///
    /// # Returns
    ///
    /// A vector of [`RelationalColumn`] representing each column in the row.
    #[cfg(feature = "sqlx-extension")]
    pub fn columns(&self) -> Vec<RelationalColumn> {
        match &self {
            #[cfg(feature = "postgres_relational_store")]
            RelationalRow::Postgres(row) => {
                let mut columns = vec![];
                for c in row.columns() {
                    columns.push(RelationalColumn::Postgres(c.to_owned()));
                }
                columns
            }
            #[cfg(feature = "sqlite_relational_store")]
            RelationalRow::Sqlite(row) => {
                let mut columns = vec![];
                for c in row.columns() {
                    columns.push(RelationalColumn::Sqlite(c.to_owned()));
                }
                columns
            }
            RelationalRow::Sink(_row) => vec![],
        }
    }

    /// Attempts to get a value from a column by position.
    ///
    /// # Type Parameters
    ///
    /// * `T` - The type to decode the column value into
    ///
    /// # Arguments
    ///
    /// * `position` - The 0-based column index
    ///
    /// # Returns
    ///
    /// The decoded value, or a `RelationalError` if decoding fails.
    #[cfg(all(
        feature = "sqlx-extension",
        feature = "postgres_relational_store",
        not(feature = "sqlite_relational_store")
    ))]
    pub fn try_get<
        'a,
        T: sqlx::Decode<'a, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Default,
    >(
        &'a self,
        position: usize,
    ) -> Result<T, RelationalError> {
        match &self {
            RelationalRow::Postgres(row) => match row.try_get::<T, usize>(position) {
                Ok(value) => Ok(value),
                Err(e) => match e {
                    sqlx::error::Error::ColumnDecode {
                        index: _,
                        source: _,
                    } => Err(RelationalError::DecodeError),
                    _ => Err(RelationalError::Generic(format!(
                        "Relational error: {:?}",
                        e
                    ))),
                },
            },
            RelationalRow::Sink(_row) => Ok(T::default()),
        }
    }

    /// Attempts to get a value from a column by position (SQLite variant).
    #[cfg(all(
        feature = "sqlx-extension",
        feature = "sqlite_relational_store",
        not(feature = "postgres_relational_store")
    ))]
    pub fn try_get<'a, T: sqlx::Decode<'a, sqlx::Sqlite> + sqlx::Type<sqlx::Sqlite> + Default>(
        &'a self,
        position: usize,
    ) -> Result<T, RelationalError> {
        match &self {
            RelationalRow::Sqlite(row) => match row.try_get::<T, usize>(position) {
                Ok(value) => Ok(value),
                Err(e) => match e {
                    sqlx::error::Error::ColumnDecode {
                        index: _,
                        source: _,
                    } => Err(RelationalError::DecodeError),
                    _ => Err(RelationalError::Generic(format!(
                        "Relational error: {:?}",
                        e
                    ))),
                },
            },
            RelationalRow::Sink(_row) => Ok(T::default()),
            #[allow(unreachable_patterns)]
            _ => Err(RelationalError::Generic(
                "Unknown relational row type used in try_get".to_string(),
            )),
        }
    }

    /// Attempts to get a value from a column by position (no SQL backend).
    #[cfg(all(
        feature = "sqlx-extension",
        not(feature = "sqlite_relational_store"),
        not(feature = "postgres_relational_store")
    ))]
    pub fn try_get<T: Default>(&self, _position: usize) -> Result<T, RelationalError> {
        match &self {
            RelationalRow::Sink(_row) => Ok(T::default()),
        }
    }
}

/// A database column that abstracts over different database backends.
///
/// Provides access to column metadata like name, ordinal position, and type.
#[cfg(feature = "sqlx-extension")]
pub enum RelationalColumn {
    /// A PostgreSQL column (requires `postgres_relational_store` feature).
    #[cfg(feature = "postgres_relational_store")]
    Postgres(sqlx::postgres::PgColumn),
    /// A SQLite column (requires `sqlite_relational_store` feature).
    #[cfg(feature = "sqlite_relational_store")]
    Sqlite(sqlx::sqlite::SqliteColumn),
    /// A no-op column for testing.
    Sink(()),
}

#[cfg(feature = "sqlx-extension")]
impl RelationalColumn {
    /// Returns the name of this column.
    pub fn name(&self) -> &str {
        match &self {
            #[cfg(feature = "postgres_relational_store")]
            RelationalColumn::Postgres(column) => column.name(),
            #[cfg(feature = "sqlite_relational_store")]
            RelationalColumn::Sqlite(column) => column.name(),
            RelationalColumn::Sink(_column) => "",
        }
    }

    /// Returns the 0-based ordinal position of this column.
    pub fn ordinal(&self) -> usize {
        match &self {
            #[cfg(feature = "postgres_relational_store")]
            RelationalColumn::Postgres(column) => column.ordinal(),
            #[cfg(feature = "sqlite_relational_store")]
            RelationalColumn::Sqlite(column) => column.ordinal(),
            RelationalColumn::Sink(_column) => 0,
        }
    }

    /// Returns the database type of this column as a string.
    pub fn type_str(&self) -> String {
        match &self {
            #[cfg(feature = "postgres_relational_store")]
            RelationalColumn::Postgres(column) => column.type_info().to_string(),
            #[cfg(feature = "sqlite_relational_store")]
            RelationalColumn::Sqlite(column) => column.type_info().to_string(),
            RelationalColumn::Sink(_column) => String::new(),
        }
    }
}

/// The result of executing a database instruction (INSERT, UPDATE, DELETE, etc.).
///
/// Contains information about affected rows and any generated values.
pub enum RelationalResult {
    /// PostgreSQL query result (requires `postgres_relational_store` feature).
    #[cfg(feature = "postgres_relational_store")]
    Postgres(sqlx::postgres::PgQueryResult),
    /// SQLite query result (requires `sqlite_relational_store` feature).
    #[cfg(feature = "sqlite_relational_store")]
    Sqlite(sqlx::sqlite::SqliteQueryResult),
    /// No-op result for testing.
    Sink(()),
}

impl From<RelationalResult> for crate::ExecuteResult {
    fn from(result: RelationalResult) -> Self {
        match result {
            #[cfg(feature = "postgres_relational_store")]
            RelationalResult::Postgres(result) => Self {
                rows_affected: result.rows_affected(),
                last_insert_id: None,
            },
            #[cfg(feature = "sqlite_relational_store")]
            RelationalResult::Sqlite(result) => Self {
                rows_affected: result.rows_affected(),
                last_insert_id: Some(result.last_insert_rowid()),
            },
            RelationalResult::Sink(()) => Self::default(),
        }
    }
}

/// A database transaction that abstracts over different database backends.
///
/// Allows executing multiple operations atomically.
#[cfg(all(
    feature = "sqlx-extension",
    any(
        feature = "postgres_relational_store",
        feature = "sqlite_relational_store"
    )
))]
pub enum RelationalTransaction<'a> {
    /// PostgreSQL transaction (requires `postgres_relational_store` feature).
    #[cfg(feature = "postgres_relational_store")]
    Postgres(sqlx::Transaction<'a, sqlx::Postgres>),
    /// SQLite transaction (requires `sqlite_relational_store` feature).
    #[cfg(feature = "sqlite_relational_store")]
    Sqlite(sqlx::Transaction<'a, sqlx::Sqlite>),
    /// No-op transaction for testing.
    Sink(()),
}

/// A database transaction (no SQL backend variant).
#[cfg(all(
    feature = "sqlx-extension",
    not(any(
        feature = "postgres_relational_store",
        feature = "sqlite_relational_store"
    ))
))]
pub enum RelationalTransaction {
    /// No-op transaction for testing.
    Sink(()),
}

/// Core trait for relational store engine implementations.
///
/// This trait defines the async interface that all relational store backends must implement.
/// It provides methods for connection management, raw SQL execution, query execution,
/// and DDL/DML operations.
///
/// # Implementors
///
/// - `ProductOSPostgresRelationalStore` - PostgreSQL backend
/// - `ProductOSSqliteRelationalStore` - SQLite backend
/// - `ProductOSSinkRelationalStore` - No-op backend for testing
///
/// # Example
///
/// ```ignore
/// use product_os_store::{ProductOSRelationalStore, Query, Fields, Table};
///
/// let mut store = ProductOSRelationalStore::new(&config);
/// store.connect().await?;
///
/// // Execute a query
/// let query = Query::QueryBasic(Fields::All, Table::Table("users".to_string()));
/// let rows = store.get_all_specific(&query).await?;
///
/// for row in rows {
///     println!("Row: {:?}", row);
/// }
/// ```
#[allow(async_fn_in_trait)]
pub trait ProductOSRelationalStoreEngine {
    /// Establishes an async connection to the database.
    ///
    /// # Errors
    ///
    /// Returns `ProductOSStoreError::ConnectionError` if the connection fails.
    async fn connect(&mut self) -> Result<(), ProductOSStoreError>;

    /// Establishes a synchronous connection to the database.
    ///
    /// This is useful for contexts where async is not available.
    ///
    /// # Errors
    ///
    /// Returns `ProductOSStoreError::ConnectionError` if the connection fails.
    fn connect_sync(&mut self) -> Result<(), ProductOSStoreError>;

    /// Closes the database connection.
    ///
    /// # Errors
    ///
    /// Returns `ProductOSStoreError::ConnectionError` if disconnection fails.
    async fn disconnect(&mut self) -> Result<(), ProductOSStoreError>;

    /// Executes a raw SQL query and returns all matching rows.
    ///
    /// # Arguments
    ///
    /// * `query` - The SQL query string to execute
    ///
    /// # Returns
    ///
    /// A vector of rows matching the query.
    ///
    /// # Security
    ///
    /// **Warning**: This method executes raw SQL. Ensure proper input validation
    /// to prevent SQL injection attacks.
    async fn get_raw(&self, query: &str) -> Result<Vec<RelationalRow>, ProductOSStoreError>;

    /// Executes a raw SQL instruction (INSERT, UPDATE, DELETE, etc.).
    ///
    /// # Arguments
    ///
    /// * `instruction` - The SQL instruction to execute
    ///
    /// # Returns
    ///
    /// The result containing affected row count and other metadata.
    async fn execute_raw(&self, instruction: &str)
        -> Result<RelationalResult, ProductOSStoreError>;

    /// Executes a raw SQL query and returns at most one row.
    ///
    /// # Arguments
    ///
    /// * `query` - The SQL query string to execute
    ///
    /// # Returns
    ///
    /// `Some(row)` if a row was found, `None` otherwise.
    async fn get_one_raw(&self, query: &str) -> Result<Option<RelationalRow>, ProductOSStoreError>;

    /// Executes a raw SQL query and returns all matching rows.
    ///
    /// Alias for `get_raw`.
    async fn get_all_raw(&self, query: &str) -> Result<Vec<RelationalRow>, ProductOSStoreError>;

    /// Executes multiple raw SQL instructions in a transaction.
    ///
    /// All instructions are executed atomically - if any fails, all are rolled back.
    ///
    /// # Arguments
    ///
    /// * `instructions` - The SQL instructions to execute
    ///
    /// # Returns
    ///
    /// Results for each instruction if all succeed.
    async fn transaction_raw(
        &self,
        instructions: &[String],
    ) -> Result<Vec<RelationalResult>, ProductOSStoreError>;

    /// Executes multiple raw SQL instructions sequentially without transaction wrapping.
    ///
    /// **Deprecated**: This method executes statements individually without atomicity guarantees.
    /// Use [`transaction_raw`] instead, which wraps all statements in a proper database transaction.
    #[deprecated(
        since = "0.0.36",
        note = "Use transaction_raw() which now uses proper BEGIN/COMMIT/ROLLBACK. This legacy method executes statements without transaction wrapping."
    )]
    async fn transaction_raw_legacy(
        &self,
        instructions: &[String],
    ) -> Result<Vec<RelationalResult>, ProductOSStoreError>;

    /// Executes multiple instructions in a transaction using the query builder.
    ///
    /// # Arguments
    ///
    /// * `instructions` - The instructions to execute
    async fn transaction(
        &self,
        instructions: &[Instruction],
    ) -> Result<Vec<RelationalResult>, ProductOSStoreError>;

    /// Executes a query and returns at most one result, mapped to the specified type.
    ///
    /// # Type Parameters
    ///
    /// * `IRO` - The type implementing `ProductOSRelationalObject` to map results to
    ///
    /// # Arguments
    ///
    /// * `query` - The query to execute
    #[cfg(feature = "sqlx-extension")]
    async fn get_one<IRO>(&self, query: &Query) -> Result<Option<IRO>, ProductOSStoreError>
    where
        IRO: crate::FromStoreRow;

    /// Executes a query and returns at most one row without type mapping.
    async fn get_one_specific(
        &self,
        query: &Query,
    ) -> Result<Option<RelationalRow>, ProductOSStoreError>;

    /// Executes a query and returns all results, mapped to the specified type.
    ///
    /// # Type Parameters
    ///
    /// * `IRO` - The type implementing `ProductOSRelationalObject` to map results to
    #[cfg(feature = "sqlx-extension")]
    async fn get_all<IRO>(&self, query: &Query) -> Result<Vec<IRO>, ProductOSStoreError>
    where
        IRO: crate::FromStoreRow;

    /// Executes a query and returns all rows without type mapping.
    async fn get_all_specific(
        &self,
        query: &Query,
    ) -> Result<Vec<RelationalRow>, ProductOSStoreError>;

    /// Executes a COUNT query based on the provided query.
    ///
    /// # Arguments
    ///
    /// * `query` - The base query (will be modified to COUNT)
    /// * `identifier_name` - The column to count (e.g., "*" or a specific column)
    async fn count(&self, query: &Query, identifier_name: &str)
        -> Result<i64, ProductOSStoreError>;

    /// Executes an instruction (INSERT, UPDATE, DELETE, etc.).
    async fn execute(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError>;

    /// Executes a CREATE instruction.
    async fn create(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError>;

    /// Executes an ALTER instruction.
    async fn alter(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError>;

    /// Executes a DROP instruction.
    async fn drop(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError>;

    /// Executes an INSERT instruction.
    async fn insert(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError>;

    /// Executes an UPDATE instruction.
    async fn update(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError>;

    /// Executes an UPSERT (INSERT ... ON CONFLICT) instruction.
    async fn upsert(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError>;

    /// Executes a DELETE instruction.
    async fn delete(
        &self,
        instruction: &Instruction,
    ) -> Result<RelationalResult, ProductOSStoreError>;

    /// Retrieves index information for a table.
    ///
    /// # Arguments
    ///
    /// * `table` - Optional table name. If `None`, returns indexes for all tables.
    async fn index(&self, table: Option<&str>) -> Result<RelationalResult, ProductOSStoreError>;

    /// Returns the total row count for a table.
    ///
    /// # Arguments
    ///
    /// * `table` - The table name to count rows in
    async fn total(&self, table: &str) -> Result<i64, ProductOSStoreError>;
}

/// Table sharding/partitioning configuration.
///
/// PostgreSQL supports table partitioning to improve query performance and
/// manageability for large tables. This enum represents different partitioning strategies.
///
/// # Partitioning Strategies
///
/// - **Range**: Partition by value ranges (e.g., dates, IDs)
/// - **Hash**: Partition by hash of column value for even distribution
/// - **List**: Partition by discrete values (e.g., regions, categories)
///
/// # Example
///
/// ```ignore
/// use product_os_store::{Sharding, Field, Table, Value};
///
/// // Partition by date range
/// let sharding = Sharding::ShardByRange(Field::Name("created_at".to_string()));
///
/// // Create a partition for January 2024
/// let partition = Sharding::ShardOfRange(
///     Table::Table("events_2024_01".to_string()),
///     Value::String("2024-01-01".to_string()),
///     Value::String("2024-02-01".to_string()),
/// );
/// ```
#[derive(Debug, Clone)]
pub enum Sharding {
    /// Defines range-based partitioning on a field.
    ShardByRange(Field),
    /// Creates a range partition with specified bounds.
    ShardOfRange(Table, Value, Value),
    /// Defines hash-based partitioning on a field.
    ShardByHash(Field),
    /// Creates a hash partition with modulus and remainder.
    ShardOfHash(Table, u16, u16),
    /// Defines list-based partitioning on a field.
    ShardByList(Field),
    /// Creates a list partition for a specific value.
    ShardOfList(Table, Value),
    /// Attaches an existing table as a range partition.
    ShardAttachByRange(Table, Value, Value),
    /// Attaches an existing table as a hash partition.
    ShardAttachByHash(Table, u16, u16),
    /// Attaches an existing table as a list partition.
    ShardAttachByList(Table, Value),
    /// Detaches a partition from the parent table.
    ShardDetach(Table),
}

/// SQL aggregate operations.
///
/// These operations are used in SELECT clauses to perform calculations
/// on groups of rows.
#[derive(Debug, Clone)]
pub enum Operation {
    /// SUM - adds all values in a column.
    Sum,
    /// AVG - calculates the average of values.
    Avg,
    /// COUNT - counts rows or non-null values.
    Count,
    /// MIN - finds the minimum value.
    Min,
    /// MAX - finds the maximum value.
    Max,
    /// CAST - converts a value to a different type.
    Cast,
}

/// SQL data types for column definitions.
///
/// These correspond to PostgreSQL/SQLite data types and are used when
/// creating or altering tables.
///
/// # References
///
/// - [PostgreSQL Data Types](https://www.postgresql.org/docs/current/datatype.html)
/// - [sqlx PostgreSQL Types](https://docs.rs/sqlx/latest/sqlx/postgres/types/index.html)
#[derive(Debug, Clone)]
pub enum DataType {
    /// NULL type (absence of value).
    Null,
    /// BOOLEAN - true/false values.
    Boolean,
    /// CHAR(n) - fixed-length character string.
    Char(i8),
    /// VARCHAR(n) - variable-length character string with maximum length.
    VarChar(u16),
    /// TEXT - unlimited length character string.
    Text,
    /// SMALLINT - 2-byte signed integer (-32,768 to 32,767).
    SmallInt,
    /// INTEGER - 4-byte signed integer.
    Int,
    /// BIGINT - 8-byte signed integer.
    BigInt,
    /// SERIAL - auto-incrementing integer (PostgreSQL).
    Serial,
    /// DOUBLE PRECISION - 8-byte floating point.
    Precision,
    /// REAL - 4-byte floating point.
    Real,
    /// NUMERIC(precision, scale) - exact decimal number.
    Numeric(u16, u8),
    /// NUMERIC without a declared precision or scale. SQLite uses TEXT to
    /// preserve decimal digits without floating-point coercion.
    NumericUnbounded,
    /// BYTEA - binary data.
    ByteA,
    /// DATE - calendar date (year, month, day).
    Date,
    /// TIME - time of day without timezone.
    Time,
    /// TIMESTAMP - date and time without timezone.
    Timestamp,
    /// TIMESTAMPTZ - date and time with timezone.
    TimestampTZ,
    /// INTERVAL - time span.
    Interval,
    /// TEXT[] - array of strings.
    TextArray,
    /// INTEGER[] - array of integers.
    IntArray,
    /// JSON - JSON text storage.
    Json,
    /// JSONB - JSON binary storage (indexed, searchable).
    JsonB,
    /// HSTORE - key-value pairs (PostgreSQL extension).
    Hstore,
    /// UUID - universally unique identifier.
    Uuid,
    /// BOX - rectangular box geometric type.
    Box,
    /// LINE - infinite line geometric type.
    Line,
    /// POINT - geometric point (x, y).
    Point,
    /// LSEG - line segment geometric type.
    LineSegment,
    /// POLYGON - closed geometric shape.
    Polygon,
    /// INET - IPv4 or IPv6 network address.
    Inet,
    /// MACADDR - MAC address.
    MacAddress,
}

/// Values that can be stored in database columns.
///
/// This enum represents all supported value types for INSERT, UPDATE,
/// and WHERE clause values.
///
/// # Example
///
/// ```ignore
/// use product_os_store::Value;
/// use chrono::Utc;
///
/// let values = vec![
///     Value::String("John".to_string()),
///     Value::Number(42),
///     Value::Boolean(true),
///     Value::DateTime(Utc::now()),
///     Value::Null,
/// ];
/// ```
#[derive(Debug, Clone)]
pub enum Value {
    /// SQL NULL value.
    Null,
    /// Raw SQL expression (use with caution).
    Raw(String),
    /// Boolean true/false.
    Boolean(bool),
    /// String value (CHAR, VARCHAR, TEXT).
    String(String),
    /// Unsigned 32-bit integer.
    UnsignedNumber(u32),
    /// Signed 32-bit integer.
    Number(i32),
    /// Unsigned 128-bit integer.
    UnsignedBigNumber(u128),
    /// Signed 128-bit integer.
    BigNumber(i128),
    /// 32-bit floating point.
    Decimal(f32),
    /// 64-bit floating point.
    BigDecimal(f64),
    /// An exact decimal value.
    Numeric(bigdecimal::BigDecimal),
    /// Binary data (BYTEA).
    ByteArray(Vec<u8>),
    /// Date/time with timezone.
    DateTime(DateTime<Utc>),
    /// UUID value.
    Uuid(uuid::Uuid),
    /// JSON value (JSON or JSONB).
    Json(serde_json::Value),
    /// JSONB set operation: `jsonb_set(target, path, value)`.
    JsonSet(Box<Value>, String, Box<Value>),
    /// Array of values.
    Array(Vec<Value>),
    /// HSTORE key-value pair.
    Hstore(Box<(String, Value)>),
}

/// Table-level constraint functions.
///
/// These are used in CREATE TABLE statements to define constraints
/// that span multiple columns.
#[derive(Debug, Clone)]
pub enum ConstraintFunction {
    /// Composite primary key across multiple columns.
    PrimaryKey(Vec<String>),
    /// Foreign key constraint: (local_columns, foreign_table, foreign_columns, actions).
    ForeignKey(Vec<String>, String, Vec<String>, Vec<Action>),
    /// Unique constraint across multiple columns.
    Unique(Vec<String>),
    /// Check constraint with a boolean expression.
    Check(Expression),
}

/// Actions for foreign key constraints.
///
/// Specifies what happens to child rows when the parent row is modified.
#[derive(Debug, Clone)]
pub enum ConstraintAction {
    /// Set the foreign key column(s) to NULL.
    SetNull,
    /// Set the foreign key column(s) to their default values.
    SetDefault,
    /// Prevent the parent modification if children exist.
    Restrict,
    /// Same as Restrict but checked at end of transaction.
    NoAction,
    /// Delete/update child rows when parent is deleted/updated.
    Cascade,
}

/// Column-level constraints.
///
/// These are applied to individual columns in CREATE TABLE or ALTER TABLE statements.
#[derive(Debug, Clone)]
pub enum Constraint {
    /// NOT NULL - column cannot contain NULL values.
    NotNull,
    /// UNIQUE - column values must be unique across all rows.
    Unique,
    /// PRIMARY KEY - unique identifier for rows.
    PrimaryKey,
    /// CHECK - column must satisfy a boolean expression.
    Check(Expression),
    /// Named constraint with custom definition.
    Constraint(String, Field),
    /// FOREIGN KEY - references another table.
    ForeignKey,
    /// GENERATED ALWAYS AS IDENTITY - always auto-generate value.
    AlwaysIdentity,
    /// GENERATED BY DEFAULT AS IDENTITY - auto-generate unless value provided.
    DefaultIdentity,
}

/// Field/column specification in queries.
///
/// Represents different ways to reference columns in SELECT, INSERT, UPDATE statements.
#[derive(Debug, Clone)]
pub enum Field {
    /// NULL literal.
    Null,
    /// Simple column name.
    Name(String),
    /// JSON/JSONB field access.
    Json(String, Option<JsonField>),
    /// Column from a specific table: `table.column`.
    NameFromTable(String, String),
    /// Column with alias: `column AS alias`.
    NameWithAlias(String, String),
    /// Column from table with alias: `table.column AS alias`.
    NameFromTableWithAlias(String, String, String),
    /// Aggregate operation on a field: `SUM(column)`, `COUNT(*)`, etc.
    Operation(Operation, Box<Field>),
    /// Column definition for CREATE TABLE.
    NewColumn(String, DataType, Vec<Constraint>),
    /// Type cast: `column::type`.
    CastAs(Box<Field>, DataType),
}

/// JSON field path navigation.
///
/// Used to access nested JSON/JSONB fields.
#[derive(Debug, Clone)]
pub enum JsonField {
    /// JSON object access (returns JSON): `->'key'`.
    Json(String, Box<Option<JsonField>>),
    /// JSON text access (returns text): `->>'key'`.
    Text(String, Box<Option<JsonField>>),
}

/// Field list specification for SELECT and INSERT clauses.
#[derive(Debug, Clone)]
pub enum Fields {
    /// SELECT * - all columns.
    All,
    /// SELECT table1.*, table2.* - all columns from specific tables.
    AllInTables(Vec<String>),
    /// Specific field specifications.
    Specific(Vec<Field>),
    /// Simple column names as strings.
    SpecificString(Vec<String>),
    /// Column names with aliases: `(column, alias)`.
    SpecificStringAliased(Vec<(String, String)>),
}

/// Table specification in FROM clauses.
#[derive(Debug, Clone)]
pub enum Table {
    /// Simple table name.
    Table(String),
    /// Table with alias: `table AS alias`.
    TableAliased(String, String),
    /// Subquery as table source.
    TableSelect(Box<Query>),
}

/// Sort order for ORDER BY clauses.
#[derive(Debug, Clone)]
pub enum SortOrder {
    /// Ascending order.
    ASC,
    /// Descending order.
    DESC,
    /// Ascending with NULLs first.
    ASCNULLSFIRST,
    /// Ascending with NULLs last.
    ASCNULLSLAST,
    /// Descending with NULLs first.
    DESCNULLSFIRST,
    /// Descending with NULLs last.
    DESCNULLSLAST,
    /// NULLs sorted first (default order).
    NULLSFIRST,
    /// NULLs sorted last (default order).
    NULLSLAST,
}

/// DISTINCT clause type.
#[derive(Debug, Clone)]
pub enum DistinctType {
    /// DISTINCT - removes duplicate rows.
    ANY,
    /// DISTINCT ON - keeps first row of each group.
    FIRST,
}

/// Boolean expressions for WHERE, HAVING, and CHECK clauses.
///
/// # Example
///
/// ```ignore
/// use product_os_store::Expression;
///
/// // Simple: status = 'active'
/// let expr = Expression::EqualTo("status".to_string(), "active".to_string());
///
/// // Complex: status = 'active' AND age > 18
/// let expr = Expression::And(
///     Box::new(Expression::EqualTo("status".to_string(), "active".to_string())),
///     Box::new(Expression::GreaterThan("age".to_string(), "18".to_string())),
/// );
///
/// // IN clause: status IN ('active', 'pending')
/// let expr = Expression::In(
///     "status".to_string(),
///     vec![Value::String("active".to_string()), Value::String("pending".to_string())],
/// );
/// ```
#[derive(Debug, Clone)]
pub enum Expression {
    /// Equality: `column = value`.
    EqualTo(String, String),
    /// Greater than: `column > value`.
    GreaterThan(String, String),
    /// Less than: `column < value`.
    LessThan(String, String),
    /// Greater than or equal: `column >= value`.
    GreaterThanEqualTo(String, String),
    /// Less than or equal: `column <= value`.
    LessThanEqualTo(String, String),
    /// Not equal: `column != value` or `column <> value`.
    NotEqualTo(String, String),
    /// Equality with subquery: `column = (SELECT ...)`.
    EqualToQuery(String, Box<Query>),
    /// Greater than with subquery.
    GreaterThanQuery(String, Box<Query>),
    /// Less than with subquery.
    LessThanQuery(String, Box<Query>),
    /// Greater than or equal with subquery.
    GreaterThanEqualToQuery(String, Box<Query>),
    /// Less than or equal with subquery.
    LessThanEqualToQuery(String, Box<Query>),
    /// Not equal with subquery.
    NotEqualToQuery(String, Box<Query>),
    /// Logical AND of two expressions.
    And(Box<Expression>, Box<Expression>),
    /// Logical AND of three expressions.
    And3(Box<Expression>, Box<Expression>, Box<Expression>),
    /// Logical AND of four expressions.
    And4(
        Box<Expression>,
        Box<Expression>,
        Box<Expression>,
        Box<Expression>,
    ),
    /// Logical AND of five expressions.
    And5(
        Box<Expression>,
        Box<Expression>,
        Box<Expression>,
        Box<Expression>,
        Box<Expression>,
    ),
    /// Logical OR of two expressions.
    Or(Box<Expression>, Box<Expression>),
    /// Logical OR of three expressions.
    Or3(Box<Expression>, Box<Expression>, Box<Expression>),
    /// Logical OR of four expressions.
    Or4(
        Box<Expression>,
        Box<Expression>,
        Box<Expression>,
        Box<Expression>,
    ),
    /// Logical OR of five expressions.
    Or5(
        Box<Expression>,
        Box<Expression>,
        Box<Expression>,
        Box<Expression>,
        Box<Expression>,
    ),
    /// IN clause: `column IN (value1, value2, ...)`.
    In(String, Vec<Value>),
    /// IN with subquery: `column IN (SELECT ...)`.
    InSelect(String, Box<Query>),
    /// ANY with subquery: `column = ANY(SELECT ...)`.
    AnySelect(String, Box<Query>),
    /// ALL with subquery: `column = ALL(SELECT ...)`.
    AllSelect(String, Box<Query>),
    /// BETWEEN: `column BETWEEN low AND high`.
    Between(String, Value, Value),
    /// LIKE pattern matching (case-sensitive).
    Like(String, String),
    /// ILIKE pattern matching (case-insensitive, PostgreSQL).
    LikeInsensitive(String, String),
    /// SIMILAR TO regex-like pattern matching.
    SimilarTo(String, String),
    /// IS NULL check.
    IsNull(String),
    /// IS NOT NULL check.
    IsNotNull(String),
    /// Logical NOT.
    Not(Box<Expression>),
    /// EXISTS subquery check.
    Exists(Box<Query>),
    /// Empty/no-op expression.
    Empty,
}

/// JOIN clause types.
///
/// # Example
///
/// ```ignore
/// use product_os_store::{Join, Table};
///
/// // INNER JOIN orders ON users.id = orders.user_id
/// let join = Join::InnerJoin(
///     Table::Table("orders".to_string()),
///     "users.id".to_string(),
///     "orders.user_id".to_string(),
/// );
/// ```
#[derive(Debug, Clone)]
pub enum Join {
    /// INNER JOIN - rows with matches in both tables.
    InnerJoin(Table, String, String),
    /// LEFT JOIN - all rows from left, matched from right.
    LeftJoin(Table, String, String),
    /// LEFT JOIN with WHERE right IS NULL - rows only in left table.
    LeftJoinNoInner(Table, String, String),
    /// RIGHT JOIN - all rows from right, matched from left.
    RightJoin(Table, String, String),
    /// RIGHT JOIN with WHERE left IS NULL - rows only in right table.
    RightJoinNoInner(Table, String, String),
    /// FULL OUTER JOIN - all rows from both tables.
    FullJoin(Table, String, String),
    /// FULL OUTER JOIN excluding matches - rows in either but not both.
    FullJoinNoInner(Table, String, String),
    /// CROSS JOIN - Cartesian product of both tables.
    CrossJoin(Table),
    /// NATURAL JOIN - join on columns with same names.
    NaturalJoin(Table),
}

/// LIMIT and OFFSET specification.
#[derive(Debug, Clone)]
pub enum Fetch {
    /// LIMIT n - return at most n rows.
    Count(u32),
    /// LIMIT n OFFSET m - return at most n rows, skipping first m.
    CountWithOffset(u32, u32),
}

/// SELECT query specification.
///
/// This enum represents different forms of SELECT queries, from simple
/// to complex with all optional clauses.
///
/// # Example
///
/// ```ignore
/// use product_os_store::{Query, Fields, Table, Expression, SortOrder, Fetch};
///
/// // Simple: SELECT * FROM users
/// let query = Query::QueryBasic(Fields::All, Table::Table("users".to_string()));
///
/// // Complex with all options
/// let query = Query::QueryComplete(
///     Table::Table("users".to_string()),
///     None,                                    // join
///     Some(Fields::All),                       // fields
///     None,                                    // distinct
///     Some(Expression::EqualTo("active".to_string(), "true".to_string())), // where
///     None,                                    // group_by
///     None,                                    // having
///     Some(vec![("name".to_string(), SortOrder::ASC)]), // order_by
///     Some(Fetch::Count(10)),                  // limit
///     None,                                    // into
/// );
/// ```
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum Query {
    /// Complete query with all optional clauses.
    ///
    /// Fields: (table, join, fields, distinct, where, group_by, having, order_by, limit, into)
    QueryComplete(
        Table,
        Option<Join>,
        Option<Fields>,
        Option<(DistinctType, Vec<String>)>,
        Option<Expression>,
        Option<Vec<String>>,
        Option<Expression>,
        Option<Vec<(String, SortOrder)>>,
        Option<Fetch>,
        Option<(bool, String)>,
    ),
    /// Simple query: SELECT fields FROM table.
    QueryBasic(Fields, Table),
    /// Multiple queries executed together.
    QueryMultiple(Vec<Query>),
    /// UNION of two queries.
    Union(Box<Query>, Box<Query>),
    /// INTERSECT of two queries.
    Intersect(Box<Query>, Box<Query>),
    /// EXCEPT (set difference) of two queries.
    Except(Box<Query>, Box<Query>),
    /// ANY subquery wrapper.
    Any(Box<Query>),
    /// ALL subquery wrapper.
    All(Box<Query>),
    /// WITH (CTE) clause.
    With(String, Box<Query>),
    /// WITH RECURSIVE (recursive CTE) clause.
    WithRecursive(String, Box<Query>),
}

/// Type of database instruction.
#[derive(Debug, Clone)]
pub enum InstructionType {
    /// CREATE TABLE/INDEX/etc.
    Create,
    /// ALTER TABLE.
    Alter,
    /// DROP TABLE/INDEX/etc.
    Drop,
    /// INSERT INTO.
    Insert,
    /// UPDATE.
    Update,
    /// INSERT ... ON CONFLICT (upsert).
    Upsert,
    /// DELETE FROM.
    Delete,
    /// Index-related operations.
    Index,
    /// Count total rows.
    Total,
}

/// Conflict target for UPSERT operations.
#[derive(Debug, Clone)]
pub enum Target {
    /// Conflict on a specific column.
    Column(String),
    /// Conflict on a named constraint.
    Constraint(String),
    /// Conflict based on WHERE clause.
    Where(Expression),
    /// Table-level constraints.
    TableConstraints(Vec<Constraint>),
}

/// Actions for DDL operations and conflict handling.
#[derive(Debug, Clone)]
pub enum Action {
    /// CREATE IF NOT EXISTS - ignore if already exists.
    DoNothingIfExists,
    /// DROP IF EXISTS - ignore if doesn't exist.
    DoNothingIfNotExists,
    /// Ignore if table is in use on DROP.
    DoNothingIfInUseOnDrop,
    /// CASCADE on DROP - drop dependent objects.
    CascadeIfInUseOnDrop,
    /// ON CONFLICT DO UPDATE - update on conflict.
    DoUpdateIfExists,
    /// ON CONFLICT DO UPDATE with specific fields and conditions.
    DoUpdateIfExistsSpecific(Vec<(Field, Value)>, Option<Expression>),
    /// ALTER TABLE ADD COLUMN.
    AddColumn(String, DataType, Vec<Constraint>),
    /// ALTER TABLE ADD CONSTRAINT.
    AddConstraint(String, ConstraintFunction),
    /// ALTER TABLE DROP COLUMN.
    DropColumn(String),
    /// ALTER TABLE DROP CONSTRAINT.
    DropConstraint(String),
    /// ALTER TABLE RENAME COLUMN.
    RenameColumn(String, String),
    /// ALTER TABLE ALTER COLUMN.
    AlterColumn(String, bool, Constraint),
    /// ALTER TABLE RENAME TO.
    RenameTable(String),
    /// DROP with RESTRICT - fail if dependencies exist.
    DoNothingIfExistsButRestrict,
    /// ON DELETE action for foreign keys.
    OnDelete(ConstraintAction),
    /// ON UPDATE action for foreign keys.
    OnUpdate(ConstraintAction),
}

/// Database instruction (DDL/DML).
///
/// Represents INSERT, UPDATE, DELETE, CREATE, ALTER, DROP operations.
///
/// # Example
///
/// ```ignore
/// use product_os_store::{Instruction, Fields, Value, Expression};
///
/// // INSERT INTO users (name, email) VALUES ('John', 'john@example.com')
/// let insert = Instruction::Insert(
///     "users".to_string(),
///     Fields::SpecificString(vec!["name".to_string(), "email".to_string()]),
///     vec![Value::String("John".to_string()), Value::String("john@example.com".to_string())],
///     None,
/// );
///
/// // DELETE FROM users WHERE id = 1
/// let delete = Instruction::Delete(
///     "users".to_string(),
///     None,
///     Expression::EqualTo("id".to_string(), "1".to_string()),
///     None,
/// );
/// ```
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant)]
pub enum Instruction {
    /// Complete instruction with all options.
    ///
    /// Fields: (type, table, columns, values, returning, where, join, target, actions, query, sharding)
    InstructionComplete(
        InstructionType,
        String,
        Option<Fields>,
        Option<Vec<Vec<Value>>>,
        Option<Fields>,
        Option<Expression>,
        Option<Table>,
        Option<Target>,
        Option<Vec<Action>>,
        Option<Query>,
        Option<Sharding>,
    ),
    /// CREATE TABLE statement.
    ///
    /// Fields: (table, columns, target, actions, as_query, sharding)
    Create(
        String,
        Option<Fields>,
        Option<Target>,
        Option<Vec<Action>>,
        Option<Query>,
        Option<Sharding>,
    ),
    /// ALTER TABLE statement.
    ///
    /// Fields: (table, action, sharding)
    Alter(String, Option<Action>, Option<Sharding>),
    /// DROP TABLE statement.
    ///
    /// Fields: (table, action)
    Drop(String, Option<Action>),
    /// INSERT statement for a single row.
    ///
    /// Fields: (table, columns, values, returning)
    Insert(String, Fields, Vec<Value>, Option<Fields>),
    /// INSERT statement for multiple rows.
    ///
    /// Fields: (table, columns, values_rows, returning)
    InsertMultiple(String, Fields, Vec<Vec<Value>>, Option<Fields>),
    /// UPSERT (INSERT ... ON CONFLICT) statement.
    ///
    /// Fields: (table, columns, values, returning, target, action)
    Upsert(String, Fields, Vec<Value>, Option<Fields>, Target, Action),
    /// UPDATE statement.
    ///
    /// Fields: (table, columns, values, join, where, returning)
    Update(
        String,
        Fields,
        Vec<Value>,
        Option<Table>,
        Expression,
        Option<Fields>,
    ),
    /// DELETE statement.
    ///
    /// Fields: (table, join, where, returning)
    Delete(String, Option<Table>, Expression, Option<Fields>),
}
