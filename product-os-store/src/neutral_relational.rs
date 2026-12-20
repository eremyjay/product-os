//! Driver-neutral values and results for relational stores.
//!
//! These types deliberately own all data crossing the store boundary.  They make
//! Rusqlite, SQLx, and future drivers interchangeable without exposing a driver's
//! row lifetime, decoder bounds, or result objects to callers.

use crate::ProductOSStoreError;
use chrono::{DateTime, Utc};

/// A value bound to a relational statement or returned in a [`Row`].
#[derive(Clone, Debug, PartialEq)]
pub enum DbValue {
    Null,
    Bool(bool),
    I64(i64),
    F64(f64),
    /// An exact, arbitrary-precision decimal (PostgreSQL NUMERIC).
    Decimal(bigdecimal::BigDecimal),
    Text(String),
    Bytes(Vec<u8>),
    Json(serde_json::Value),
    Timestamp(DateTime<Utc>),
    Uuid(uuid::Uuid),
}

/// A parameterized SQL statement. Values are never interpolated into `sql`.
#[derive(Clone, Debug, PartialEq)]
pub struct Statement {
    pub sql: String,
    pub parameters: Vec<DbValue>,
}

impl Statement {
    pub fn new(sql: impl Into<String>, parameters: impl IntoIterator<Item = DbValue>) -> Self {
        Self {
            sql: sql.into(),
            parameters: parameters.into_iter().collect(),
        }
    }

    pub fn raw(sql: impl Into<String>) -> Self {
        Self::new(sql, [])
    }
}

/// An owned database row, indexed by column name or result position.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    values: Vec<(String, DbValue)>,
}

impl Row {
    pub fn new<N: Into<String>>(values: impl IntoIterator<Item = (N, DbValue)>) -> Self {
        Self {
            values: values
                .into_iter()
                .map(|(name, value)| (name.into(), value))
                .collect(),
        }
    }

    pub fn get<T: FromDbValue>(&self, name: &str) -> Result<T, ProductOSStoreError> {
        let value = self.value(name).ok_or_else(|| {
            ProductOSStoreError::ReadError(format!("column `{name}` was not returned"))
        })?;
        T::from_db_value(value)
    }

    /// Look up a value by column name or its zero-based result position.
    /// Positions follow the query's column order, including duplicate names.
    pub fn try_get<'a, T: FromDbValue>(
        &self,
        index: impl Into<RowIndex<'a>>,
    ) -> Result<T, ProductOSStoreError> {
        let index = index.into();
        let value = match index {
            RowIndex::Name(name) => self.value(name),
            RowIndex::Position(position) => self.values.get(position).map(|(_, value)| value),
        }
        .ok_or_else(|| {
            ProductOSStoreError::ReadError(format!("column {index:?} was not returned"))
        })?;
        T::from_db_value(value)
    }

    pub fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        name: &str,
    ) -> Result<T, ProductOSStoreError> {
        let value = self.value(name).ok_or_else(|| {
            ProductOSStoreError::ReadError(format!("column `{name}` was not returned"))
        })?;
        let value = match value {
            DbValue::Null => serde_json::Value::Null,
            DbValue::Json(value) => value.clone(),
            DbValue::Text(value) => serde_json::from_str(value)
                .map_err(|error| ProductOSStoreError::ReadError(error.to_string()))?,
            value => {
                return Err(ProductOSStoreError::ReadError(format!(
                    "cannot decode {:?} as JSON",
                    value
                )))
            }
        };
        serde_json::from_value(value)
            .map_err(|error| ProductOSStoreError::ReadError(error.to_string()))
    }

    pub fn value(&self, name: &str) -> Option<&DbValue> {
        self.values
            .iter()
            .find(|(column, _)| column == name)
            .map(|(_, value)| value)
    }
    pub fn columns(&self) -> impl Iterator<Item = &str> {
        self.values.iter().map(|(name, _)| name.as_str())
    }
}

/// A column name or zero-based position in a query result.
#[derive(Clone, Copy, Debug)]
pub enum RowIndex<'a> {
    Name(&'a str),
    Position(usize),
}

impl<'a> From<&'a str> for RowIndex<'a> {
    fn from(name: &'a str) -> Self {
        Self::Name(name)
    }
}

impl<'a> From<&'a String> for RowIndex<'a> {
    fn from(name: &'a String) -> Self {
        Self::Name(name)
    }
}

impl From<usize> for RowIndex<'_> {
    fn from(position: usize) -> Self {
        Self::Position(position)
    }
}

/// Conversion from a driver-neutral database value.
pub trait FromDbValue: Sized {
    fn from_db_value(value: &DbValue) -> Result<Self, ProductOSStoreError>;
}

macro_rules! exact_value {
    ($type:ty, $variant:ident) => {
        impl FromDbValue for $type {
            fn from_db_value(value: &DbValue) -> Result<Self, ProductOSStoreError> {
                match value {
                    DbValue::$variant(value) => Ok(value.clone()),
                    _ => Err(ProductOSStoreError::ReadError(format!(
                        "cannot decode {:?} as {}",
                        value,
                        stringify!($type)
                    ))),
                }
            }
        }
    };
}

exact_value!(bool, Bool);
exact_value!(i64, I64);
exact_value!(f64, F64);
exact_value!(String, Text);
exact_value!(Vec<u8>, Bytes);
impl FromDbValue for bigdecimal::BigDecimal {
    fn from_db_value(value: &DbValue) -> Result<Self, ProductOSStoreError> {
        match value {
            DbValue::Decimal(value) => Ok(value.clone()),
            // SQLite can preserve decimals in TEXT columns. Never convert via
            // floating point, which would silently lose precision.
            DbValue::Text(value) => {
                value
                    .parse()
                    .map_err(|error: bigdecimal::ParseBigDecimalError| {
                        ProductOSStoreError::ReadError(error.to_string())
                    })
            }
            DbValue::I64(value) => Ok((*value).into()),
            value => Err(ProductOSStoreError::ReadError(format!(
                "cannot decode {value:?} as an exact decimal"
            ))),
        }
    }
}
impl FromDbValue for serde_json::Value {
    fn from_db_value(value: &DbValue) -> Result<Self, ProductOSStoreError> {
        match value {
            DbValue::Json(value) => Ok(value.clone()),
            DbValue::Text(value) => serde_json::from_str(value)
                .map_err(|error| ProductOSStoreError::ReadError(error.to_string())),
            value => Err(ProductOSStoreError::ReadError(format!(
                "cannot decode {:?} as JSON",
                value
            ))),
        }
    }
}

impl FromDbValue for DateTime<Utc> {
    fn from_db_value(value: &DbValue) -> Result<Self, ProductOSStoreError> {
        match value {
            DbValue::Timestamp(value) => Ok(*value),
            DbValue::Text(value) => DateTime::parse_from_rfc3339(value)
                .map(|value| value.with_timezone(&Utc))
                .map_err(|error| ProductOSStoreError::ReadError(error.to_string())),
            value => Err(ProductOSStoreError::ReadError(format!(
                "cannot decode {:?} as timestamp",
                value
            ))),
        }
    }
}

impl FromDbValue for uuid::Uuid {
    fn from_db_value(value: &DbValue) -> Result<Self, ProductOSStoreError> {
        match value {
            DbValue::Uuid(value) => Ok(*value),
            DbValue::Text(value) => uuid::Uuid::parse_str(value)
                .map_err(|error| ProductOSStoreError::ReadError(error.to_string())),
            value => Err(ProductOSStoreError::ReadError(format!(
                "cannot decode {:?} as UUID",
                value
            ))),
        }
    }
}

macro_rules! integer_value {
    ($type:ty) => {
        impl FromDbValue for $type {
            fn from_db_value(value: &DbValue) -> Result<Self, ProductOSStoreError> {
                let value = match value {
                    DbValue::I64(value) => *value,
                    DbValue::Text(value) => value
                        .parse::<i64>()
                        .map_err(|error| ProductOSStoreError::ReadError(error.to_string()))?,
                    value => {
                        return Err(ProductOSStoreError::ReadError(format!(
                            "cannot decode {:?} as {}",
                            value,
                            stringify!($type)
                        )))
                    }
                };
                <$type>::try_from(value)
                    .map_err(|error| ProductOSStoreError::ReadError(error.to_string()))
            }
        }
    };
}

integer_value!(i8);
integer_value!(i16);
integer_value!(i32);
integer_value!(u8);
integer_value!(u16);
integer_value!(u32);
integer_value!(u64);

impl FromDbValue for f32 {
    fn from_db_value(value: &DbValue) -> Result<Self, ProductOSStoreError> {
        match value {
            DbValue::F64(value) => Ok(*value as f32),
            DbValue::I64(value) => Ok(*value as f32),
            DbValue::Text(value) => value.parse().map_err(|error: std::num::ParseFloatError| {
                ProductOSStoreError::ReadError(error.to_string())
            }),
            value => Err(ProductOSStoreError::ReadError(format!(
                "cannot decode {:?} as f32",
                value
            ))),
        }
    }
}

impl FromDbValue for i128 {
    fn from_db_value(value: &DbValue) -> Result<Self, ProductOSStoreError> {
        match value {
            DbValue::I64(value) => Ok((*value).into()),
            DbValue::Text(value) => value.parse().map_err(|error: std::num::ParseIntError| {
                ProductOSStoreError::ReadError(error.to_string())
            }),
            value => Err(ProductOSStoreError::ReadError(format!(
                "cannot decode {:?} as i128",
                value
            ))),
        }
    }
}

impl FromDbValue for u128 {
    fn from_db_value(value: &DbValue) -> Result<Self, ProductOSStoreError> {
        match value {
            DbValue::I64(value) => {
                (*value)
                    .try_into()
                    .map_err(|error: std::num::TryFromIntError| {
                        ProductOSStoreError::ReadError(error.to_string())
                    })
            }
            DbValue::Text(value) => value.parse().map_err(|error: std::num::ParseIntError| {
                ProductOSStoreError::ReadError(error.to_string())
            }),
            value => Err(ProductOSStoreError::ReadError(format!(
                "cannot decode {:?} as u128",
                value
            ))),
        }
    }
}

impl<T: FromDbValue> FromDbValue for Option<T> {
    fn from_db_value(value: &DbValue) -> Result<Self, ProductOSStoreError> {
        match value {
            DbValue::Null => Ok(None),
            value => T::from_db_value(value).map(Some),
        }
    }
}

/// Driver-neutral outcome for data-changing statements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExecuteResult {
    pub rows_affected: u64,
    pub last_insert_id: Option<i64>,
}

/// Maps an owned store row to a domain object.
pub trait FromStoreRow: Sized {
    fn from_store_row(row: &Row) -> Result<Self, ProductOSStoreError>;
}

/// Minimal, synchronous execution surface shared by embedded relational drivers.
///
/// The trait deliberately has no connection, pool, row-lifetime, or transaction
/// associated types. A driver that needs asynchronous pooling can provide an
/// adapter with the same `Statement`/`Row` contract.
pub trait RelationalExecutor {
    fn query(&self, statement: &Statement) -> Result<Vec<Row>, ProductOSStoreError>;
    fn execute(&self, statement: &Statement) -> Result<ExecuteResult, ProductOSStoreError>;
}
