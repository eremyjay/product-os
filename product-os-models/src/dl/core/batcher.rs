//! Bridge between `product-os-models::data` types and Burn tensors.
//!
//! Converts [`DatasetHandle`] and
//! [`ColumnData`] into feature/target
//! vectors suitable for the DL training loop.

use crate::core::types::ModelError;
use crate::data::dataset::{ColumnData, DatasetHandle};

/// Extract feature and target vectors from a dataset.
///
/// All feature columns are converted to `f64`. The last column is treated as
/// the target. For classification tasks, string targets are encoded as one-hot
/// vectors; for regression, numeric targets are passed through directly.
///
/// # Arguments
///
/// * `dataset` - The dataset to extract from.
/// * `target_col_idx` - Index of the target column (default: last column).
/// * `is_classification` - Whether to one-hot encode the target.
///
/// # Returns
///
/// `(features, targets, class_labels)` where:
/// - `features`: `Vec<Vec<f64>>` of shape `[n_samples, n_features]`
/// - `targets`: `Vec<Vec<f64>>` of shape `[n_samples, n_outputs]`
/// - `class_labels`: `Option<Vec<String>>` with class names (classification only)
pub fn extract_features_targets(
    dataset: &DatasetHandle,
    target_col_idx: Option<usize>,
    is_classification: bool,
) -> Result<(Vec<Vec<f64>>, Vec<Vec<f64>>, Option<Vec<String>>), ModelError> {
    let data = dataset
        .data
        .as_ref()
        .ok_or_else(|| ModelError::InvalidInput("Dataset has no in-memory data".into()))?;

    let n_cols = data.len();
    if n_cols < 2 {
        return Err(ModelError::InvalidInput(
            "Dataset must have at least 2 columns (features + target)".into(),
        ));
    }

    let target_idx = target_col_idx.unwrap_or(n_cols - 1);
    let n_rows = dataset.row_count;

    // Build feature matrix (all columns except target)
    let feature_indices: Vec<usize> = (0..n_cols).filter(|&i| i != target_idx).collect();
    let n_features = feature_indices.len();

    let mut features: Vec<Vec<f64>> = Vec::with_capacity(n_rows);
    for row_idx in 0..n_rows {
        let mut row = Vec::with_capacity(n_features);
        for &col_idx in &feature_indices {
            let val = data[col_idx].get_as_f64(row_idx).unwrap_or(0.0);
            row.push(val);
        }
        features.push(row);
    }

    // Build target matrix
    let (targets, class_labels) = if is_classification {
        // Collect unique class labels
        let mut labels: Vec<String> = Vec::new();
        for row_idx in 0..n_rows {
            let label = data[target_idx].get_as_str(row_idx).unwrap_or_default();
            if !labels.contains(&label) {
                labels.push(label);
            }
        }
        labels.sort();

        // One-hot encode
        let n_classes = labels.len();
        let mut targets: Vec<Vec<f64>> = Vec::with_capacity(n_rows);
        for row_idx in 0..n_rows {
            let label = data[target_idx].get_as_str(row_idx).unwrap_or_default();
            let mut one_hot = vec![0.0; n_classes];
            if let Some(idx) = labels.iter().position(|l| *l == label) {
                one_hot[idx] = 1.0;
            }
            targets.push(one_hot);
        }

        (targets, Some(labels))
    } else {
        // Regression: single target value
        let mut targets: Vec<Vec<f64>> = Vec::with_capacity(n_rows);
        for row_idx in 0..n_rows {
            let val = data[target_idx].get_as_f64(row_idx).unwrap_or(0.0);
            targets.push(vec![val]);
        }
        (targets, None)
    };

    Ok((features, targets, class_labels))
}

/// Split feature/target arrays into train and validation sets.
///
/// # Arguments
///
/// * `features` - All features `[n_samples, n_features]`
/// * `targets` - All targets `[n_samples, n_outputs]`
/// * `validation_split` - Fraction of data to hold out for validation (0.0 - 1.0)
///
/// # Returns
///
/// `(train_features, train_targets, val_features, val_targets)`
pub fn train_val_split(
    features: &[Vec<f64>],
    targets: &[Vec<f64>],
    validation_split: f64,
) -> (Vec<Vec<f64>>, Vec<Vec<f64>>, Vec<Vec<f64>>, Vec<Vec<f64>>) {
    let n = features.len();
    let val_size = (n as f64 * validation_split).ceil() as usize;
    let train_size = n - val_size;

    let train_features = features[..train_size].to_vec();
    let train_targets = targets[..train_size].to_vec();
    let val_features = features[train_size..].to_vec();
    let val_targets = targets[train_size..].to_vec();

    (train_features, train_targets, val_features, val_targets)
}

/// Convert a single `ColumnData` column to a `Vec<f64>`, replacing missing values with 0.
pub fn column_to_f64(col: &ColumnData) -> Vec<f64> {
    match col {
        ColumnData::Float64(v) => v.iter().map(|x| x.unwrap_or(0.0)).collect(),
        ColumnData::Int64(v) => v.iter().map(|x| x.unwrap_or(0) as f64).collect(),
        ColumnData::Bool(v) => v
            .iter()
            .map(|x| if x.unwrap_or(false) { 1.0 } else { 0.0 })
            .collect(),
        ColumnData::Str(_) => {
            // String columns cannot be directly converted to f64
            // This would need encoding (done separately)
            vec![0.0; col.len()]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::dataset::*;

    fn make_test_dataset() -> DatasetHandle {
        DatasetHandle {
            id: "test".into(),
            name: "Test".into(),
            schema: DatasetSchema {
                columns: vec![
                    ColumnDef {
                        name: "x1".into(),
                        column_type: ColumnType::Float64,
                        nullable: false,
                        unique_count: None,
                    },
                    ColumnDef {
                        name: "x2".into(),
                        column_type: ColumnType::Float64,
                        nullable: false,
                        unique_count: None,
                    },
                    ColumnDef {
                        name: "target".into(),
                        column_type: ColumnType::Categorical,
                        nullable: false,
                        unique_count: Some(2),
                    },
                ],
            },
            row_count: 4,
            source: DataSource::InMemory,
            created_at: 0,
            data: Some(vec![
                ColumnData::Float64(vec![Some(1.0), Some(2.0), Some(3.0), Some(4.0)]),
                ColumnData::Float64(vec![Some(0.1), Some(0.2), Some(0.3), Some(0.4)]),
                ColumnData::Str(vec![
                    Some("A".into()),
                    Some("B".into()),
                    Some("A".into()),
                    Some("B".into()),
                ]),
            ]),
        }
    }

    #[test]
    fn test_extract_features_classification() {
        let ds = make_test_dataset();
        let (features, targets, labels) = extract_features_targets(&ds, None, true).unwrap();

        assert_eq!(features.len(), 4);
        assert_eq!(features[0].len(), 2); // 2 feature columns
        assert_eq!(targets.len(), 4);
        assert_eq!(targets[0].len(), 2); // 2 classes

        let labels = labels.unwrap();
        assert_eq!(labels.len(), 2);
        assert!(labels.contains(&"A".to_string()));
        assert!(labels.contains(&"B".to_string()));
    }

    #[test]
    fn test_extract_features_regression() {
        let ds = DatasetHandle {
            id: "test".into(),
            name: "Test".into(),
            schema: DatasetSchema {
                columns: vec![
                    ColumnDef {
                        name: "x".into(),
                        column_type: ColumnType::Float64,
                        nullable: false,
                        unique_count: None,
                    },
                    ColumnDef {
                        name: "y".into(),
                        column_type: ColumnType::Float64,
                        nullable: false,
                        unique_count: None,
                    },
                ],
            },
            row_count: 3,
            source: DataSource::InMemory,
            created_at: 0,
            data: Some(vec![
                ColumnData::Float64(vec![Some(1.0), Some(2.0), Some(3.0)]),
                ColumnData::Float64(vec![Some(10.0), Some(20.0), Some(30.0)]),
            ]),
        };
        let (features, targets, labels) = extract_features_targets(&ds, None, false).unwrap();

        assert_eq!(features.len(), 3);
        assert_eq!(features[0].len(), 1);
        assert_eq!(targets.len(), 3);
        assert_eq!(targets[0].len(), 1);
        assert_eq!(targets[0][0], 10.0);
        assert!(labels.is_none());
    }

    #[test]
    fn test_train_val_split() {
        let features = vec![vec![1.0], vec![2.0], vec![3.0], vec![4.0], vec![5.0]];
        let targets = vec![vec![0.0], vec![1.0], vec![0.0], vec![1.0], vec![0.0]];

        let (tf, tt, vf, vt) = train_val_split(&features, &targets, 0.4);
        assert_eq!(tf.len(), 3); // 5 - ceil(5*0.4) = 5 - 2 = 3
        assert_eq!(tt.len(), 3);
        assert_eq!(vf.len(), 2);
        assert_eq!(vt.len(), 2);
    }

    #[test]
    fn test_column_to_f64() {
        let col = ColumnData::Float64(vec![Some(1.0), None, Some(3.0)]);
        let vals = column_to_f64(&col);
        assert_eq!(vals, vec![1.0, 0.0, 3.0]);

        let col = ColumnData::Int64(vec![Some(1), Some(2), Some(3)]);
        let vals = column_to_f64(&col);
        assert_eq!(vals, vec![1.0, 2.0, 3.0]);

        let col = ColumnData::Bool(vec![Some(true), Some(false), None]);
        let vals = column_to_f64(&col);
        assert_eq!(vals, vec![1.0, 0.0, 0.0]);
    }
}
