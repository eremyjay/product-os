//! Data loading, schema inference, and dataset management.
//!
//! This module provides:
//!
//! - **`dataset`** -- `DatasetHandle`, `DatasetSchema`, `ColumnType`,
//!   `DataSource`, and the `DataLoader` trait.
//! - **`loaders`** -- Concrete loaders for CSV, JSON, and (optionally)
//!   Parquet and Arrow formats.
//! - **`schema`** -- Automatic schema inference from data samples.
//! - **`validation`** -- Data quality checks (missing values, type
//!   mismatches, duplicates, outliers).
//! - **`splitting`** -- Train/test/validation splitting strategies
//!   (random, stratified, time-series, k-fold).
//! - **`samples`** -- Bundled sample datasets (Iris, Wine, Titanic, etc.)
//!   and synthetic data generators.
//! - **`store`** -- `DatasetStore` trait for metadata persistence.

pub mod dataset;
pub mod loaders;
pub mod samples;
pub mod schema;
pub mod splitting;
pub mod store;
pub mod validation;

// Re-export key types for ergonomic access.
pub use dataset::{
    generate_id, now_timestamp, ColumnData, ColumnDef, ColumnType, DataBatch, DataLoader,
    DataSource, DatasetHandle, DatasetSchema, FileFormat,
};
pub use schema::infer_schema;
pub use splitting::{kfold_splits, split, DataSplit, SplitStrategy};
pub use store::DatasetStore;
pub use validation::{validate, ColumnStats, ValidationIssue, ValidationReport};
