//! Dataset handle, schema, and column type definitions.
//!
//! [`DatasetHandle`] is the primary metadata type for a loaded dataset.
//! It carries the schema, row count, data source, and the actual column
//! data (when loaded into memory).
//!
//! # Quick Start
//!
//! ```rust,ignore
//! use product_os_models::data::loaders::CsvLoader;
//! use product_os_models::data::{DataLoader, DataSource, FileFormat};
//!
//! let loader = CsvLoader::new();
//! let source = DataSource::File {
//!     path: "data.csv".into(),
//!     format: FileFormat::Csv,
//! };
//! let dataset = loader.load(&source).unwrap();
//! println!("{} rows, {} columns", dataset.row_count, dataset.schema.columns.len());
//! ```

use crate::core::types::ModelError;

/// Handle to a loaded dataset -- lightweight metadata + data reference.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DatasetHandle {
    /// Unique identifier for this dataset.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Column definitions (types, nullability, etc.).
    pub schema: DatasetSchema,
    /// Total number of rows.
    pub row_count: usize,
    /// Where the data came from.
    pub source: DataSource,
    /// Unix timestamp (seconds) when the dataset was created / loaded.
    pub created_at: i64,
    /// Actual column data (populated when loaded into memory).
    #[serde(skip)]
    pub data: Option<Vec<ColumnData>>,
}

/// Schema describing the columns of a dataset.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DatasetSchema {
    /// Ordered list of column definitions.
    pub columns: Vec<ColumnDef>,
}

impl DatasetSchema {
    /// Find the index of a column by name.
    pub fn column_index(&self, name: &str) -> Option<usize> {
        self.columns.iter().position(|c| c.name == name)
    }
}

/// Definition of a single column.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ColumnDef {
    /// Column name.
    pub name: String,
    /// Detected or declared column type.
    pub column_type: ColumnType,
    /// Whether the column contains null / missing values.
    pub nullable: bool,
    /// Approximate number of unique values (set during schema inference).
    pub unique_count: Option<usize>,
}

/// Supported column data types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ColumnType {
    /// 64-bit floating point.
    Float64,
    /// 64-bit signed integer.
    Int64,
    /// Boolean.
    Bool,
    /// Categorical (low-cardinality string).
    Categorical,
    /// Free-form text (high-cardinality string).
    Text,
    /// Date/time value.
    DateTime,
    /// Type could not be determined.
    Unknown,
}

/// Where the data was loaded from.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum DataSource {
    /// Loaded from a file on disk.
    File {
        /// File path.
        path: String,
        /// File format.
        format: FileFormat,
    },
    /// Created in memory (e.g., synthetic data).
    InMemory,
    /// Loaded from a database query.
    Database {
        /// Connection identifier.
        connection_id: String,
        /// SQL or query string.
        query: String,
    },
    /// One of the bundled sample datasets.
    Sample {
        /// Sample dataset name (e.g., `"iris"`).
        name: String,
    },
}

/// Supported file formats for data loading.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FileFormat {
    /// Comma-separated values.
    Csv,
    /// JSON (array or JSON Lines).
    Json,
    /// Apache Parquet.
    Parquet,
    /// Apache Arrow IPC.
    Arrow,
}

/// Typed column data stored in memory.
#[derive(Debug, Clone)]
pub enum ColumnData {
    /// Column of `f64` values (with optional nulls).
    Float64(Vec<Option<f64>>),
    /// Column of `i64` values (with optional nulls).
    Int64(Vec<Option<i64>>),
    /// Column of boolean values (with optional nulls).
    Bool(Vec<Option<bool>>),
    /// Column of string values (with optional nulls).
    Str(Vec<Option<String>>),
}

impl ColumnData {
    /// Number of rows in this column.
    pub fn len(&self) -> usize {
        match self {
            ColumnData::Float64(v) => v.len(),
            ColumnData::Int64(v) => v.len(),
            ColumnData::Bool(v) => v.len(),
            ColumnData::Str(v) => v.len(),
        }
    }

    /// Whether the column has no rows.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Get the string value at `index`, converting from any type.
    pub fn get_as_str(&self, index: usize) -> Option<String> {
        match self {
            ColumnData::Float64(v) => v.get(index)?.as_ref().map(|x| x.to_string()),
            ColumnData::Int64(v) => v.get(index)?.as_ref().map(|x| x.to_string()),
            ColumnData::Bool(v) => v.get(index)?.as_ref().map(|x| x.to_string()),
            ColumnData::Str(v) => v.get(index)?.clone(),
        }
    }

    /// Get the `f64` value at `index`, if applicable.
    pub fn get_as_f64(&self, index: usize) -> Option<f64> {
        match self {
            ColumnData::Float64(v) => v.get(index).and_then(|x| *x),
            ColumnData::Int64(v) => v.get(index).and_then(|x| x.map(|i| i as f64)),
            _ => None,
        }
    }
}

/// A batch of rows (used by streaming loaders).
pub struct DataBatch {
    /// Column data for this batch.
    pub columns: Vec<ColumnData>,
    /// Number of rows in this batch.
    pub row_count: usize,
}

/// Trait implemented by all data format loaders.
pub trait DataLoader: Send + Sync {
    /// Load all data into memory and return a [`DatasetHandle`].
    fn load(&self, source: &DataSource) -> Result<DatasetHandle, ModelError>;

    /// Load data in streaming batches for large files.
    fn load_streaming(
        &self,
        source: &DataSource,
        batch_size: usize,
    ) -> Result<Box<dyn Iterator<Item = Result<DataBatch, ModelError>>>, ModelError>;

    /// Infer the schema from a sample of the data (first `sample_size` rows).
    fn infer_schema(
        &self,
        source: &DataSource,
        sample_size: usize,
    ) -> Result<DatasetSchema, ModelError>;
}

/// Generate a unique dataset ID.
pub fn generate_id() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!("ds-{:x}", ts)
}

/// Get the current Unix timestamp in seconds.
pub fn now_timestamp() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_column_type_serialization() {
        let types = vec![
            ColumnType::Float64,
            ColumnType::Int64,
            ColumnType::Bool,
            ColumnType::Categorical,
            ColumnType::Text,
            ColumnType::DateTime,
            ColumnType::Unknown,
        ];
        for ct in types {
            let json = serde_json::to_string(&ct).unwrap();
            let de: ColumnType = serde_json::from_str(&json).unwrap();
            assert_eq!(ct, de);
        }
    }

    #[test]
    fn test_dataset_handle_serialization() {
        let handle = DatasetHandle {
            id: "ds-001".into(),
            name: "test".into(),
            schema: DatasetSchema {
                columns: vec![ColumnDef {
                    name: "x".into(),
                    column_type: ColumnType::Float64,
                    nullable: false,
                    unique_count: Some(100),
                }],
            },
            row_count: 100,
            source: DataSource::InMemory,
            created_at: 1700000000,
            data: None,
        };
        let json = serde_json::to_string(&handle).unwrap();
        let de: DatasetHandle = serde_json::from_str(&json).unwrap();
        assert_eq!(de.id, "ds-001");
        assert_eq!(de.schema.columns.len(), 1);
    }

    #[test]
    fn test_file_format_serialization() {
        let fmts = vec![
            FileFormat::Csv,
            FileFormat::Json,
            FileFormat::Parquet,
            FileFormat::Arrow,
        ];
        for fmt in fmts {
            let json = serde_json::to_string(&fmt).unwrap();
            let de: FileFormat = serde_json::from_str(&json).unwrap();
            assert_eq!(fmt, de);
        }
    }

    #[test]
    fn test_data_source_variants() {
        let file_src = DataSource::File {
            path: "/tmp/data.csv".into(),
            format: FileFormat::Csv,
        };
        let json = serde_json::to_string(&file_src).unwrap();
        assert!(json.contains("File"));

        let sample_src = DataSource::Sample {
            name: "iris".into(),
        };
        let json = serde_json::to_string(&sample_src).unwrap();
        assert!(json.contains("iris"));
    }

    #[test]
    fn test_column_data_len_and_get() {
        let col = ColumnData::Float64(vec![Some(1.0), None, Some(3.0)]);
        assert_eq!(col.len(), 3);
        assert!(!col.is_empty());
        assert_eq!(col.get_as_f64(0), Some(1.0));
        assert_eq!(col.get_as_f64(1), None);
        assert_eq!(col.get_as_str(0), Some("1".to_string()));

        let str_col = ColumnData::Str(vec![Some("hello".into()), None]);
        assert_eq!(str_col.get_as_str(0), Some("hello".to_string()));
        assert_eq!(str_col.get_as_str(1), None);
    }

    #[test]
    fn test_schema_column_index() {
        let schema = DatasetSchema {
            columns: vec![
                ColumnDef {
                    name: "a".into(),
                    column_type: ColumnType::Float64,
                    nullable: false,
                    unique_count: None,
                },
                ColumnDef {
                    name: "b".into(),
                    column_type: ColumnType::Text,
                    nullable: true,
                    unique_count: None,
                },
            ],
        };
        assert_eq!(schema.column_index("a"), Some(0));
        assert_eq!(schema.column_index("b"), Some(1));
        assert_eq!(schema.column_index("c"), None);
    }

    #[test]
    fn test_generate_id() {
        let id = generate_id();
        assert!(id.starts_with("ds-"));
    }
}
