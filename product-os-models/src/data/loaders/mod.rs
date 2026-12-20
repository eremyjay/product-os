//! Data format loaders.
//!
//! Each sub-module provides a concrete implementation of the `DataLoader`
//! trait for a specific file format.

pub mod csv_loader;
pub mod json_loader;

pub use csv_loader::CsvLoader;
pub use json_loader::JsonLoader;
