//! KnnImputer: fills missing numeric values using K-nearest neighbors.
//!
//! For each row with a missing value, the imputer finds the K closest rows
//! (using Euclidean distance over the non-missing features) and fills the
//! missing value with the mean of the neighbors' corresponding values.

use crate::core::ModelError;
use crate::data::{ColumnData, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{
    assert_fitted, extract_f64_column, numeric_column_indices, Transform,
};

/// Fills missing numeric values using K-nearest neighbor averaging.
///
/// # Algorithm
///
/// 1. For each row with missing values, compute the Euclidean distance to
///    all other complete rows using the features that are present in both.
/// 2. Select the K nearest rows.
/// 3. Fill each missing value with the mean of the corresponding values
///    from the K nearest neighbors.
pub struct KnnImputer {
    /// Number of neighbors to use.
    pub k: usize,
    /// Training data matrix (complete rows only), stored after fitting.
    /// Each inner vec is one row of numeric values.
    training_matrix: Vec<Vec<f64>>,
    /// Indices of numeric columns.
    column_indices: Vec<usize>,
    fitted: bool,
}

impl KnnImputer {
    /// Create a new KnnImputer with the specified number of neighbors.
    pub fn new(k: usize) -> Self {
        Self {
            k,
            training_matrix: Vec::new(),
            column_indices: Vec::new(),
            fitted: false,
        }
    }
}

impl Transform for KnnImputer {
    fn name(&self) -> &str {
        "KnnImputer"
    }

    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        self.column_indices = numeric_column_indices(schema);
        if self.column_indices.is_empty() {
            self.fitted = true;
            return Ok(());
        }

        // Extract all numeric columns.
        let mut col_values: Vec<Vec<Option<f64>>> = Vec::new();
        for &col_idx in &self.column_indices {
            col_values.push(extract_f64_column(data, col_idx)?);
        }

        // Store all rows (including those with missing values for reference).
        self.training_matrix = Vec::with_capacity(data.row_count);
        for row in 0..data.row_count {
            let mut row_values: Vec<f64> = Vec::with_capacity(self.column_indices.len());
            let mut complete = true;
            for col_vals in &col_values {
                match col_vals[row] {
                    Some(v) => row_values.push(v),
                    None => {
                        complete = false;
                        row_values.push(f64::NAN);
                    }
                }
            }
            // Store only complete rows as reference neighbors.
            if complete {
                self.training_matrix.push(row_values);
            }
        }

        if self.training_matrix.is_empty() {
            return Err(ModelError::InvalidInput(
                "KnnImputer: no complete rows found for neighbor reference".into(),
            ));
        }

        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;
        if self.column_indices.is_empty() {
            return Ok(DataBatch {
                columns: data.columns.clone(),
                row_count: data.row_count,
            });
        }

        // Extract numeric columns.
        let mut col_values: Vec<Vec<Option<f64>>> = Vec::new();
        for &col_idx in &self.column_indices {
            col_values.push(extract_f64_column(data, col_idx)?);
        }

        let n_cols = self.column_indices.len();
        let k = self.k.min(self.training_matrix.len());

        // For each row, impute missing values.
        let mut imputed_cols: Vec<Vec<Option<f64>>> = col_values.clone();

        for row in 0..data.row_count {
            // Check if this row has missing values.
            let missing_indices: Vec<usize> = (0..n_cols)
                .filter(|&c| col_values[c][row].is_none())
                .collect();

            if missing_indices.is_empty() {
                continue;
            }

            // Get the present features for distance computation.
            let present_indices: Vec<usize> = (0..n_cols)
                .filter(|&c| col_values[c][row].is_some())
                .collect();

            if present_indices.is_empty() {
                // All features are missing -- fill with training set mean.
                for &c in &missing_indices {
                    let mean: f64 = self.training_matrix.iter().map(|r| r[c]).sum::<f64>()
                        / self.training_matrix.len() as f64;
                    imputed_cols[c][row] = Some(mean);
                }
                continue;
            }

            // Compute distances to all training rows.
            let row_values: Vec<f64> = present_indices
                .iter()
                .map(|&c| col_values[c][row].unwrap())
                .collect();

            let mut distances: Vec<(usize, f64)> = self
                .training_matrix
                .iter()
                .enumerate()
                .map(|(i, train_row)| {
                    let dist: f64 = present_indices
                        .iter()
                        .zip(row_values.iter())
                        .map(|(&c, &val)| (train_row[c] - val).powi(2))
                        .sum::<f64>();
                    (i, dist.sqrt())
                })
                .collect();

            distances.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            let neighbors: Vec<usize> = distances.iter().take(k).map(|(i, _)| *i).collect();

            // Fill missing values with neighbor means.
            for &c in &missing_indices {
                let sum: f64 = neighbors.iter().map(|&i| self.training_matrix[i][c]).sum();
                imputed_cols[c][row] = Some(sum / neighbors.len() as f64);
            }
        }

        // Rebuild columns.
        let mut columns = data.columns.clone();
        for (i, &col_idx) in self.column_indices.iter().enumerate() {
            columns[col_idx] = ColumnData::Float64(imputed_cols[i].clone());
        }

        Ok(DataBatch {
            columns,
            row_count: data.row_count,
        })
    }

    fn is_fitted(&self) -> bool {
        self.fitted
    }

    fn to_json(&self) -> Result<serde_json::Value, ModelError> {
        Ok(serde_json::json!({
            "type": "KnnImputer",
            "k": self.k,
            "training_matrix": self.training_matrix,
            "column_indices": self.column_indices,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let k = json.get("k").and_then(|v| v.as_u64()).unwrap_or(5) as usize;
        let training_matrix: Vec<Vec<f64>> = serde_json::from_value(
            json.get("training_matrix")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let column_indices: Vec<usize> = serde_json::from_value(
            json.get("column_indices")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(KnnImputer {
            k,
            training_matrix,
            column_indices,
            fitted,
        }))
    }
}
