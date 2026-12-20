//! Internal SQLx adapters for the driver-neutral statement API.

use crate::relational_store::RelationalResult;
use crate::{DbValue, ExecuteResult, ProductOSStoreError, RelationalRow, Statement};

// OID 0 asks PostgreSQL to infer the parameter type from the SQL context.
// This lets an untyped Store NULL be bound to UUID, NUMERIC, and other columns.
#[cfg(feature = "postgres_relational_store")]
struct PgNull;

#[cfg(feature = "postgres_relational_store")]
impl sqlx::Type<sqlx::Postgres> for PgNull {
    fn type_info() -> sqlx::postgres::PgTypeInfo {
        sqlx::postgres::PgTypeInfo::with_oid(sqlx::postgres::types::Oid(0))
    }
}

#[cfg(feature = "postgres_relational_store")]
impl<'q> sqlx::Encode<'q, sqlx::Postgres> for PgNull {
    fn encode_by_ref(
        &self,
        _: &mut sqlx::postgres::PgArgumentBuffer,
    ) -> Result<sqlx::encode::IsNull, sqlx::error::BoxDynError> {
        Ok(sqlx::encode::IsNull::Yes)
    }
}

macro_rules! bind_null {
    (postgres, $query:ident) => {
        $query.bind(super::PgNull)
    };
    (sqlite, $query:ident) => {
        $query.bind(Option::<i64>::None)
    };
}

macro_rules! bind_special {
    (postgres, $query:ident, Decimal, $value:ident) => {
        $query.bind($value.clone())
    };
    (sqlite, $query:ident, Decimal, $value:ident) => {
        $query.bind($value.to_string())
    };
    (postgres, $query:ident, Json, $value:ident) => {
        $query.bind(sqlx::types::Json($value.clone()))
    };
    (sqlite, $query:ident, Json, $value:ident) => {
        $query.bind($value.to_string())
    };
    (postgres, $query:ident, Timestamp, $value:ident) => {
        $query.bind(*$value)
    };
    (sqlite, $query:ident, Timestamp, $value:ident) => {
        $query.bind($value.to_rfc3339())
    };
    (postgres, $query:ident, Uuid, $value:ident) => {
        $query.bind(*$value)
    };
    (sqlite, $query:ident, Uuid, $value:ident) => {
        $query.bind($value.to_string())
    };
}

macro_rules! statement_adapter {
    ($module:ident, $db:ty, $arguments:ty, $variant:ident) => {
        pub(crate) mod $module {
            use super::*;

            fn bind(statement: &Statement) -> sqlx::query::Query<'_, $db, $arguments> {
                let mut query = sqlx::query::<$db>(crate::trusted_sql(&statement.sql));
                for value in &statement.parameters {
                    query = match value {
                        DbValue::Null => bind_null!($module, query),
                        DbValue::Bool(value) => query.bind(*value),
                        DbValue::I64(value) => query.bind(*value),
                        DbValue::F64(value) => query.bind(*value),
                        DbValue::Decimal(value) => bind_special!($module, query, Decimal, value),
                        DbValue::Text(value) => query.bind(value.clone()),
                        DbValue::Bytes(value) => query.bind(value.clone()),
                        DbValue::Json(value) => bind_special!($module, query, Json, value),
                        DbValue::Timestamp(value) => {
                            bind_special!($module, query, Timestamp, value)
                        }
                        DbValue::Uuid(value) => bind_special!($module, query, Uuid, value),
                    };
                }
                query
            }

            pub(crate) async fn query(
                pool: &sqlx::Pool<$db>,
                statement: &Statement,
            ) -> Result<Vec<crate::Row>, ProductOSStoreError> {
                bind(statement)
                    .fetch_all(pool)
                    .await
                    .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "query"))?
                    .into_iter()
                    .map(|row| RelationalRow::$variant(row).into_store_row())
                    .collect()
            }

            pub(crate) async fn execute(
                pool: &sqlx::Pool<$db>,
                statement: &Statement,
            ) -> Result<ExecuteResult, ProductOSStoreError> {
                bind(statement)
                    .execute(pool)
                    .await
                    .map(|result| RelationalResult::$variant(result).into())
                    .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "execute"))
            }

            pub(crate) async fn transaction(
                pool: &sqlx::Pool<$db>,
                statements: &[Statement],
            ) -> Result<Vec<ExecuteResult>, ProductOSStoreError> {
                let mut tx = pool
                    .begin()
                    .await
                    .map_err(|e| ProductOSStoreError::from_sqlx_at(e, "transaction_begin"))?;
                let mut results = Vec::with_capacity(statements.len());
                let mut progress = crate::TransactionProgress::default();
                for statement in statements {
                    match bind(statement).execute(&mut *tx).await {
                        Ok(result) => {
                            let result: ExecuteResult = RelationalResult::$variant(result).into();
                            progress.statements_completed =
                                progress.statements_completed.saturating_add(1);
                            progress.rows_affected =
                                progress.rows_affected.saturating_add(result.rows_affected);
                            results.push(result);
                        }
                        Err(error) => {
                            let primary = Box::new(ProductOSStoreError::from_sqlx_at(
                                error,
                                "transaction_execute",
                            ));
                            let rollback = tx.rollback().await.err().map(|e| {
                                Box::new(ProductOSStoreError::from_sqlx_at(
                                    e,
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
                        primary: Box::new(ProductOSStoreError::from_sqlx_at(
                            e,
                            "transaction_commit",
                        )),
                        progress,
                    })?;
                Ok(results)
            }
        }
    };
}

#[cfg(feature = "postgres_relational_store")]
statement_adapter!(
    postgres,
    sqlx::Postgres,
    sqlx::postgres::PgArguments,
    Postgres
);
#[cfg(feature = "sqlite_relational_store")]
statement_adapter!(sqlite, sqlx::Sqlite, sqlx::sqlite::SqliteArguments, Sqlite);
