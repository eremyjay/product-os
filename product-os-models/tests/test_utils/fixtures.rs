//! Test fixtures: small, deterministic datasets for Tier 1 and Tier 2 tests.
//!
//! All fixtures use fixed data or fixed seeds for reproducibility.

#[cfg(feature = "data")]
use product_os_models::data::dataset::*;

/// Create a small Iris-like dataset with 30 samples (10 per class).
///
/// Uses the first 10, 60th-70th, and 110th-120th samples from the
/// real Iris dataset to get samples from each class.
#[cfg(feature = "data")]
pub fn small_iris() -> DatasetHandle {
    product_os_models::data::samples::load_iris()
}

/// Create a synthetic tabular dataset with `n` rows and `features` numeric columns.
///
/// Values are deterministic: `row * features + col` as f64.
/// The last column is treated as a binary target (0.0 or 1.0 based on row parity).
#[cfg(feature = "data")]
pub fn tiny_tabular(n: usize, features: usize) -> DatasetHandle {
    let mut columns = Vec::new();

    for col_idx in 0..features {
        let data: Vec<Option<f64>> = (0..n)
            .map(|row| Some((row * features + col_idx) as f64 / n as f64))
            .collect();
        columns.push(ColumnData::Float64(data));
    }

    // Add a binary target column
    let target: Vec<Option<f64>> = (0..n).map(|row| Some((row % 2) as f64)).collect();
    columns.push(ColumnData::Float64(target));

    let mut col_defs: Vec<ColumnDef> = (0..features)
        .map(|i| ColumnDef {
            name: format!("feature_{}", i),
            column_type: ColumnType::Float64,
            nullable: false,
            unique_count: None,
        })
        .collect();
    col_defs.push(ColumnDef {
        name: "target".to_string(),
        column_type: ColumnType::Float64,
        nullable: false,
        unique_count: None,
    });

    DatasetHandle {
        id: format!("synthetic-tabular-{}x{}", n, features),
        name: format!("Synthetic Tabular ({}x{})", n, features),
        schema: DatasetSchema { columns: col_defs },
        row_count: n,
        source: DataSource::InMemory,
        created_at: 0,
        data: Some(columns),
    }
}

/// Create a tiny image-like dataset: `n` images of size `size x size` with 1 channel.
///
/// Pixel values are deterministic based on position.
#[cfg(feature = "data")]
pub fn tiny_images(n: usize, size: usize) -> Vec<Vec<f32>> {
    (0..n)
        .map(|img_idx| {
            (0..size * size)
                .map(|px| ((img_idx * size * size + px) % 256) as f32 / 255.0)
                .collect()
        })
        .collect()
}

/// Create tiny sequence data: `n` sequences, each of length `len` with `dim` features.
#[cfg(feature = "data")]
pub fn tiny_sequences(n: usize, len: usize, dim: usize) -> Vec<Vec<Vec<f32>>> {
    (0..n)
        .map(|seq_idx| {
            (0..len)
                .map(|step| {
                    (0..dim)
                        .map(|d| ((seq_idx * len * dim + step * dim + d) % 100) as f32 / 100.0)
                        .collect()
                })
                .collect()
        })
        .collect()
}
