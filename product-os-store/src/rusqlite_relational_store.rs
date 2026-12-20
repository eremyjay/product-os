//! Embedded SQLite implementation of the driver-neutral relational API.

use crate::{
    DbValue, ExecuteResult, ProductOSStoreError, RelationalExecutor, RelationalKind,
    RelationalStore, Row, Statement,
};
use rusqlite::{
    params_from_iter,
    types::{Value, ValueRef},
    Connection,
};

/// A synchronous, embedded SQLite store. It intentionally owns one connection;
/// callers that need async pooling should select an SQLx backend instead.
pub struct RusqliteRelationalStore {
    path: String,
    connection: Option<Connection>,
}

impl RusqliteRelationalStore {
    pub fn new(config: &RelationalStore) -> Result<Self, ProductOSStoreError> {
        if config.kind != RelationalKind::Sqlite {
            return Err(ProductOSStoreError::UnsupportedFeature(
                "RusqliteRelationalStore requires RelationalKind::Sqlite".into(),
            ));
        }
        Ok(Self {
            path: config.db_name.clone(),
            connection: None,
        })
    }

    pub fn connect(&mut self) -> Result<(), ProductOSStoreError> {
        let connection = Connection::open(&self.path).map_err(database_error)?;
        connection
            .execute_batch("PRAGMA foreign_keys = ON;")
            .map_err(database_error)?;
        self.connection = Some(connection);
        Ok(())
    }

    pub fn disconnect(&mut self) {
        self.connection = None;
    }

    pub fn query(&self, statement: &Statement) -> Result<Vec<Row>, ProductOSStoreError> {
        let connection = self.connection()?;
        let mut query = connection.prepare(&statement.sql).map_err(database_error)?;
        let columns = query.column_names().map(str::to_owned).collect::<Vec<_>>();
        let parameters = statement
            .parameters
            .iter()
            .map(to_sql_value)
            .collect::<Result<Vec<_>, _>>()?;
        let mut rows = query
            .query(params_from_iter(parameters))
            .map_err(database_error)?;
        let mut result = Vec::new();
        while let Some(row) = rows.next().map_err(database_error)? {
            let mut values = Vec::with_capacity(columns.len());
            for (index, name) in columns.iter().enumerate() {
                values.push((
                    name.clone(),
                    from_sql_value(row.get_ref(index).map_err(database_error)?)?,
                ));
            }
            result.push(Row::new(values));
        }
        Ok(result)
    }

    pub fn query_one(&self, statement: &Statement) -> Result<Option<Row>, ProductOSStoreError> {
        Ok(self.query(statement)?.into_iter().next())
    }

    pub fn execute(&self, statement: &Statement) -> Result<ExecuteResult, ProductOSStoreError> {
        let connection = self.connection()?;
        let parameters = statement
            .parameters
            .iter()
            .map(to_sql_value)
            .collect::<Result<Vec<_>, _>>()?;
        let rows_affected = connection
            .execute(&statement.sql, params_from_iter(parameters))
            .map_err(database_error)?;
        Ok(ExecuteResult {
            rows_affected: rows_affected as u64,
            last_insert_id: Some(connection.last_insert_rowid()),
        })
    }

    pub fn transaction(
        &mut self,
        statements: &[Statement],
    ) -> Result<Vec<ExecuteResult>, ProductOSStoreError> {
        let transaction = self
            .connection_mut()?
            .transaction()
            .map_err(database_error)?;
        let mut results = Vec::with_capacity(statements.len());
        for statement in statements {
            let parameters = statement
                .parameters
                .iter()
                .map(to_sql_value)
                .collect::<Result<Vec<_>, _>>()?;
            let rows_affected = transaction
                .execute(&statement.sql, params_from_iter(parameters))
                .map_err(database_error)?;
            results.push(ExecuteResult {
                rows_affected: rows_affected as u64,
                last_insert_id: Some(transaction.last_insert_rowid()),
            });
        }
        transaction.commit().map_err(database_error)?;
        Ok(results)
    }

    fn connection(&self) -> Result<&Connection, ProductOSStoreError> {
        self.connection.as_ref().ok_or_else(|| {
            ProductOSStoreError::ConnectionError(
                "store is not connected; call connect first".into(),
            )
        })
    }

    fn connection_mut(&mut self) -> Result<&mut Connection, ProductOSStoreError> {
        self.connection.as_mut().ok_or_else(|| {
            ProductOSStoreError::ConnectionError(
                "store is not connected; call connect first".into(),
            )
        })
    }
}

impl RelationalExecutor for RusqliteRelationalStore {
    fn query(&self, statement: &Statement) -> Result<Vec<Row>, ProductOSStoreError> {
        Self::query(self, statement)
    }

    fn execute(&self, statement: &Statement) -> Result<ExecuteResult, ProductOSStoreError> {
        Self::execute(self, statement)
    }
}

fn database_error(error: rusqlite::Error) -> ProductOSStoreError {
    ProductOSStoreError::QueryError(error.to_string())
}

fn to_sql_value(value: &DbValue) -> Result<Value, ProductOSStoreError> {
    Ok(match value {
        DbValue::Null => Value::Null,
        DbValue::Bool(value) => Value::Integer(i64::from(*value)),
        DbValue::I64(value) => Value::Integer(*value),
        DbValue::F64(value) => Value::Real(*value),
        // SQLite NUMERIC affinity can coerce text to REAL. Use a TEXT column
        // when exact decimal storage is required.
        DbValue::Decimal(value) => Value::Text(value.to_string()),
        DbValue::Text(value) => Value::Text(value.clone()),
        DbValue::Bytes(value) => Value::Blob(value.clone()),
        DbValue::Json(value) => Value::Text(
            serde_json::to_string(value)
                .map_err(|error| ProductOSStoreError::QueryError(error.to_string()))?,
        ),
        DbValue::Timestamp(value) => Value::Text(value.to_rfc3339()),
        DbValue::Uuid(value) => Value::Text(value.to_string()),
    })
}

fn from_sql_value(value: ValueRef<'_>) -> Result<DbValue, ProductOSStoreError> {
    Ok(match value {
        ValueRef::Null => DbValue::Null,
        ValueRef::Integer(value) => DbValue::I64(value),
        ValueRef::Real(value) => DbValue::F64(value),
        ValueRef::Text(value) => DbValue::Text(
            std::str::from_utf8(value)
                .map_err(|error| ProductOSStoreError::ReadError(error.to_string()))?
                .to_owned(),
        ),
        ValueRef::Blob(value) => DbValue::Bytes(value.to_vec()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> RelationalStore {
        RelationalStore {
            kind: RelationalKind::Sqlite,
            db_name: ":memory:".into(),
            ..Default::default()
        }
    }

    #[test]
    fn binds_values_and_returns_owned_rows() {
        let mut store = RusqliteRelationalStore::new(&config()).unwrap();
        store.connect().unwrap();
        store
            .execute(&Statement::raw(
                "CREATE TABLE task (id INTEGER PRIMARY KEY, title TEXT NOT NULL)",
            ))
            .unwrap();
        store
            .execute(&Statement::new(
                "INSERT INTO task (title) VALUES (?1)",
                [DbValue::Text("neutral API".into())],
            ))
            .unwrap();
        let row = store
            .query_one(&Statement::new(
                "SELECT id, title FROM task WHERE title = ?1",
                [DbValue::Text("neutral API".into())],
            ))
            .unwrap()
            .unwrap();
        assert_eq!(row.get::<String>("title").unwrap(), "neutral API");
        assert_eq!(row.get::<i64>("id").unwrap(), 1);
    }

    #[test]
    fn exact_decimal_roundtrips_through_text() {
        let mut store = RusqliteRelationalStore::new(&config()).unwrap();
        store.connect().unwrap();
        store
            .execute(&Statement::raw(
                "CREATE TABLE amounts (amount TEXT NOT NULL)",
            ))
            .unwrap();
        let exact: bigdecimal::BigDecimal =
            "12345678901234567890.12345678901234567890".parse().unwrap();
        store
            .transaction(&[Statement::new(
                "INSERT INTO amounts VALUES (?1)",
                [DbValue::Decimal(exact.clone())],
            )])
            .unwrap();
        let row = store
            .query_one(&Statement::raw("SELECT amount FROM amounts"))
            .unwrap()
            .unwrap();
        assert_eq!(row.get::<bigdecimal::BigDecimal>("amount").unwrap(), exact);
        assert!(
            <bigdecimal::BigDecimal as crate::FromDbValue>::from_db_value(&DbValue::F64(0.1))
                .is_err()
        );
    }
}
