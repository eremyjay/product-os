//! Data validation and quality checks.
//!
//! Analyses a loaded dataset and produces a [`ValidationReport`] containing
//! detected issues (missing values, type mismatches, duplicates, outliers)
//! and per-column statistics.

use std::collections::HashSet;

use crate::core::types::ModelError;
use crate::data::dataset::{ColumnData, ColumnType, DatasetHandle};

/// Complete validation report for a dataset.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ValidationReport {
    /// Total rows in the dataset.
    pub total_rows: usize,
    /// Detected issues.
    pub issues: Vec<ValidationIssue>,
    /// Per-column statistics.
    pub column_stats: Vec<ColumnStats>,
}

/// A single validation issue detected in the dataset.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum ValidationIssue {
    /// Column has missing / null values.
    MissingValues {
        /// Column name.
        column: String,
        /// Number of missing values.
        count: usize,
        /// Percentage of total rows.
        percentage: f64,
    },
    /// A value does not match the expected column type.
    TypeMismatch {
        /// Column name.
        column: String,
        /// Expected type.
        expected: ColumnType,
        /// The problematic value.
        found: String,
        /// Row index (0-based).
        row: usize,
    },
    /// Duplicate rows detected.
    DuplicateRows {
        /// Number of duplicate rows.
        count: usize,
    },
    /// Values outside the expected range (outliers).
    OutOfRange {
        /// Column name.
        column: String,
        /// Lower fence.
        min: f64,
        /// Upper fence.
        max: f64,
        /// Number of values outside range.
        outlier_count: usize,
    },
}

/// Descriptive statistics for a single column.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ColumnStats {
    /// Column name.
    pub name: String,
    /// Number of null / missing values.
    pub null_count: usize,
    /// Number of unique non-null values.
    pub unique_count: usize,
    /// Minimum value (numeric columns only).
    pub min: Option<f64>,
    /// Maximum value (numeric columns only).
    pub max: Option<f64>,
    /// Mean value (numeric columns only).
    pub mean: Option<f64>,
    /// Standard deviation (numeric columns only).
    pub std_dev: Option<f64>,
}

/// Validate a dataset and produce a [`ValidationReport`].
///
/// Checks for:
/// - **Missing values** per column (count and percentage).
/// - **Type mismatches** when string data does not match the expected column type.
/// - **Duplicate rows** across all columns.
/// - **Outliers** in numeric columns using the IQR (interquartile range) method.
///
/// Also computes descriptive statistics (min, max, mean, std_dev) for each
/// numeric column, and null/unique counts for all columns.
///
/// Returns an error if the dataset has no in-memory data loaded.
pub fn validate(dataset: &DatasetHandle) -> Result<ValidationReport, ModelError> {
    let data = dataset.data.as_ref().ok_or_else(|| {
        ModelError::InvalidInput("Dataset has no in-memory data to validate".into())
    })?;

    let total_rows = dataset.row_count;
    let mut issues = Vec::new();
    let mut column_stats = Vec::new();

    for (i, col_def) in dataset.schema.columns.iter().enumerate() {
        let col = data.get(i);
        let stats = compute_column_stats(
            &col_def.name,
            col,
            total_rows,
            &mut issues,
            col_def.column_type,
        );
        column_stats.push(stats);
    }

    // Check for duplicate rows
    let dup_count = detect_duplicates(data, total_rows);
    if dup_count > 0 {
        issues.push(ValidationIssue::DuplicateRows { count: dup_count });
    }

    Ok(ValidationReport {
        total_rows,
        issues,
        column_stats,
    })
}

/// Compute statistics for a single column and populate issues.
fn compute_column_stats(
    name: &str,
    col: Option<&ColumnData>,
    total_rows: usize,
    issues: &mut Vec<ValidationIssue>,
    expected_type: ColumnType,
) -> ColumnStats {
    let col = match col {
        Some(c) => c,
        None => {
            return ColumnStats {
                name: name.to_string(),
                null_count: total_rows,
                unique_count: 0,
                min: None,
                max: None,
                mean: None,
                std_dev: None,
            }
        }
    };

    match col {
        ColumnData::Float64(values) => {
            let null_count = values.iter().filter(|v| v.is_none()).count();
            let non_null: Vec<f64> = values.iter().filter_map(|v| *v).collect();
            let unique: HashSet<u64> = non_null.iter().map(|f| f.to_bits()).collect();

            if null_count > 0 {
                issues.push(ValidationIssue::MissingValues {
                    column: name.to_string(),
                    count: null_count,
                    percentage: if total_rows == 0 {
                        0.0
                    } else {
                        null_count as f64 / total_rows as f64 * 100.0
                    },
                });
            }

            let stats = numeric_stats(&non_null);

            if stats.outlier_count > 0 {
                issues.push(ValidationIssue::OutOfRange {
                    column: name.to_string(),
                    min: stats.lower_fence,
                    max: stats.upper_fence,
                    outlier_count: stats.outlier_count,
                });
            }

            ColumnStats {
                name: name.to_string(),
                null_count,
                unique_count: unique.len(),
                min: stats.min,
                max: stats.max,
                mean: stats.mean,
                std_dev: stats.std_dev,
            }
        }
        ColumnData::Int64(values) => {
            let null_count = values.iter().filter(|v| v.is_none()).count();
            let non_null: Vec<f64> = values.iter().filter_map(|v| v.map(|i| i as f64)).collect();
            let unique: HashSet<i64> = values.iter().filter_map(|v| *v).collect();

            if null_count > 0 {
                issues.push(ValidationIssue::MissingValues {
                    column: name.to_string(),
                    count: null_count,
                    percentage: if total_rows == 0 {
                        0.0
                    } else {
                        null_count as f64 / total_rows as f64 * 100.0
                    },
                });
            }

            let stats = numeric_stats(&non_null);

            if stats.outlier_count > 0 {
                issues.push(ValidationIssue::OutOfRange {
                    column: name.to_string(),
                    min: stats.lower_fence,
                    max: stats.upper_fence,
                    outlier_count: stats.outlier_count,
                });
            }

            ColumnStats {
                name: name.to_string(),
                null_count,
                unique_count: unique.len(),
                min: stats.min,
                max: stats.max,
                mean: stats.mean,
                std_dev: stats.std_dev,
            }
        }
        ColumnData::Bool(values) => {
            let null_count = values.iter().filter(|v| v.is_none()).count();
            let unique: HashSet<bool> = values.iter().filter_map(|v| *v).collect();

            if null_count > 0 {
                issues.push(ValidationIssue::MissingValues {
                    column: name.to_string(),
                    count: null_count,
                    percentage: if total_rows == 0 {
                        0.0
                    } else {
                        null_count as f64 / total_rows as f64 * 100.0
                    },
                });
            }

            ColumnStats {
                name: name.to_string(),
                null_count,
                unique_count: unique.len(),
                min: None,
                max: None,
                mean: None,
                std_dev: None,
            }
        }
        ColumnData::Str(values) => {
            let null_count = values.iter().filter(|v| v.is_none()).count();
            let unique: HashSet<&str> = values.iter().filter_map(|v| v.as_deref()).collect();

            if null_count > 0 {
                issues.push(ValidationIssue::MissingValues {
                    column: name.to_string(),
                    count: null_count,
                    percentage: if total_rows == 0 {
                        0.0
                    } else {
                        null_count as f64 / total_rows as f64 * 100.0
                    },
                });
            }

            // Type mismatch checks for numeric expected types
            if matches!(expected_type, ColumnType::Float64 | ColumnType::Int64) {
                for (row, val) in values.iter().enumerate() {
                    if let Some(s) = val {
                        let ok = match expected_type {
                            ColumnType::Float64 => s.parse::<f64>().is_ok(),
                            ColumnType::Int64 => s.parse::<i64>().is_ok(),
                            _ => true,
                        };
                        if !ok {
                            issues.push(ValidationIssue::TypeMismatch {
                                column: name.to_string(),
                                expected: expected_type,
                                found: s.clone(),
                                row,
                            });
                        }
                    }
                }
            }

            ColumnStats {
                name: name.to_string(),
                null_count,
                unique_count: unique.len(),
                min: None,
                max: None,
                mean: None,
                std_dev: None,
            }
        }
    }
}

/// Result of numeric statistics computation.
struct NumericStatsResult {
    min: Option<f64>,
    max: Option<f64>,
    mean: Option<f64>,
    std_dev: Option<f64>,
    lower_fence: f64,
    upper_fence: f64,
    outlier_count: usize,
}

/// Compute numeric statistics and detect outliers using the IQR method.
///
/// NaN values are filtered out before computing statistics.
fn numeric_stats(values: &[f64]) -> NumericStatsResult {
    let clean: Vec<f64> = values.iter().copied().filter(|v| !v.is_nan()).collect();

    if clean.is_empty() {
        return NumericStatsResult {
            min: None,
            max: None,
            mean: None,
            std_dev: None,
            lower_fence: 0.0,
            upper_fence: 0.0,
            outlier_count: 0,
        };
    }

    let min = clean.iter().copied().fold(f64::INFINITY, f64::min);
    let max = clean.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let sum: f64 = clean.iter().sum();
    let mean = sum / clean.len() as f64;
    let variance: f64 = clean.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / clean.len() as f64;
    let std_dev = variance.sqrt();

    let mut sorted = clean;
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let q1 = percentile(&sorted, 25.0);
    let q3 = percentile(&sorted, 75.0);
    let iqr = q3 - q1;
    let lower_fence = q1 - 1.5 * iqr;
    let upper_fence = q3 + 1.5 * iqr;
    let outlier_count = sorted
        .iter()
        .filter(|v| **v < lower_fence || **v > upper_fence)
        .count();

    NumericStatsResult {
        min: Some(min),
        max: Some(max),
        mean: Some(mean),
        std_dev: Some(std_dev),
        lower_fence,
        upper_fence,
        outlier_count,
    }
}

/// Compute the p-th percentile of a sorted slice.
fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let k = (p / 100.0) * (sorted.len() - 1) as f64;
    let floor = k.floor() as usize;
    let ceil = k.ceil() as usize;
    if floor == ceil {
        sorted[floor]
    } else {
        let d = k - floor as f64;
        sorted[floor] * (1.0 - d) + sorted[ceil] * d
    }
}

/// Detect duplicate rows by hashing string representations.
fn detect_duplicates(data: &[ColumnData], total_rows: usize) -> usize {
    if data.is_empty() || total_rows == 0 {
        return 0;
    }

    let mut seen = HashSet::new();
    let mut dup_count = 0;

    for row_idx in 0..total_rows {
        let mut row_key = String::new();
        for col in data {
            let val = col.get_as_str(row_idx).unwrap_or_default();
            row_key.push_str(&val);
            row_key.push('\x1F'); // unit separator
        }
        if !seen.insert(row_key) {
            dup_count += 1;
        }
    }

    dup_count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::dataset::*;

    fn make_dataset(columns: Vec<ColumnData>, col_defs: Vec<ColumnDef>) -> DatasetHandle {
        let row_count = columns.first().map_or(0, |c| c.len());
        DatasetHandle {
            id: "test".into(),
            name: "test".into(),
            schema: DatasetSchema { columns: col_defs },
            row_count,
            source: DataSource::InMemory,
            created_at: 0,
            data: Some(columns),
        }
    }

    #[test]
    fn test_validate_missing_values() {
        let col = ColumnData::Float64(vec![Some(1.0), None, Some(3.0), None]);
        let def = ColumnDef {
            name: "x".into(),
            column_type: ColumnType::Float64,
            nullable: true,
            unique_count: None,
        };
        let ds = make_dataset(vec![col], vec![def]);
        let report = validate(&ds).unwrap();
        let missing_issues: Vec<_> = report
            .issues
            .iter()
            .filter(|i| matches!(i, ValidationIssue::MissingValues { .. }))
            .collect();
        assert_eq!(missing_issues.len(), 1);
        if let ValidationIssue::MissingValues {
            count, percentage, ..
        } = &missing_issues[0]
        {
            assert_eq!(*count, 2);
            assert!((percentage - 50.0).abs() < 0.01);
        }
    }

    #[test]
    fn test_validate_duplicates() {
        let col = ColumnData::Str(vec![Some("a".into()), Some("b".into()), Some("a".into())]);
        let def = ColumnDef {
            name: "x".into(),
            column_type: ColumnType::Text,
            nullable: false,
            unique_count: None,
        };
        let ds = make_dataset(vec![col], vec![def]);
        let report = validate(&ds).unwrap();
        let dup_issues: Vec<_> = report
            .issues
            .iter()
            .filter(|i| matches!(i, ValidationIssue::DuplicateRows { .. }))
            .collect();
        assert_eq!(dup_issues.len(), 1);
        if let ValidationIssue::DuplicateRows { count } = &dup_issues[0] {
            assert_eq!(*count, 1);
        }
    }

    #[test]
    fn test_validate_outliers() {
        // 1, 2, 3, 4, 5, 100 -- 100 is an outlier
        let col = ColumnData::Float64(vec![
            Some(1.0),
            Some(2.0),
            Some(3.0),
            Some(4.0),
            Some(5.0),
            Some(100.0),
        ]);
        let def = ColumnDef {
            name: "x".into(),
            column_type: ColumnType::Float64,
            nullable: false,
            unique_count: None,
        };
        let ds = make_dataset(vec![col], vec![def]);
        let report = validate(&ds).unwrap();
        let outlier_issues: Vec<_> = report
            .issues
            .iter()
            .filter(|i| matches!(i, ValidationIssue::OutOfRange { .. }))
            .collect();
        assert!(!outlier_issues.is_empty());
    }

    #[test]
    fn test_column_stats() {
        let col = ColumnData::Float64(vec![Some(1.0), Some(2.0), Some(3.0), Some(4.0), Some(5.0)]);
        let def = ColumnDef {
            name: "x".into(),
            column_type: ColumnType::Float64,
            nullable: false,
            unique_count: None,
        };
        let ds = make_dataset(vec![col], vec![def]);
        let report = validate(&ds).unwrap();
        assert_eq!(report.column_stats.len(), 1);
        let stats = &report.column_stats[0];
        assert_eq!(stats.null_count, 0);
        assert_eq!(stats.unique_count, 5);
        assert_eq!(stats.min, Some(1.0));
        assert_eq!(stats.max, Some(5.0));
        assert!((stats.mean.unwrap() - 3.0).abs() < 0.01);
    }

    #[test]
    fn test_validate_no_data() {
        let ds = DatasetHandle {
            id: "test".into(),
            name: "test".into(),
            schema: DatasetSchema { columns: vec![] },
            row_count: 0,
            source: DataSource::InMemory,
            created_at: 0,
            data: None,
        };
        assert!(validate(&ds).is_err());
    }

    #[test]
    fn test_numeric_stats_empty() {
        let result = numeric_stats(&[]);
        assert!(result.min.is_none());
        assert!(result.max.is_none());
        assert!(result.mean.is_none());
        assert!(result.std_dev.is_none());
        assert_eq!(result.outlier_count, 0);
    }

    #[test]
    fn test_numeric_stats_nan_filtering() {
        let result = numeric_stats(&[1.0, f64::NAN, 3.0, 5.0]);
        assert_eq!(result.min, Some(1.0));
        assert_eq!(result.max, Some(5.0));
        assert_eq!(result.mean, Some(3.0));
    }

    #[test]
    fn test_outlier_fences_reported() {
        let col = ColumnData::Float64(vec![
            Some(1.0),
            Some(2.0),
            Some(3.0),
            Some(4.0),
            Some(5.0),
            Some(100.0),
        ]);
        let def = ColumnDef {
            name: "x".into(),
            column_type: ColumnType::Float64,
            nullable: false,
            unique_count: None,
        };
        let ds = make_dataset(vec![col], vec![def]);
        let report = validate(&ds).unwrap();
        let outlier = report
            .issues
            .iter()
            .find(|i| matches!(i, ValidationIssue::OutOfRange { .. }));
        if let Some(ValidationIssue::OutOfRange { min, max, .. }) = outlier {
            assert!(*min < 1.0, "lower fence should be below min data value");
            assert!(
                *max < 100.0,
                "upper fence should be below the outlier value"
            );
        }
    }

    #[test]
    fn test_type_mismatch_detection() {
        let col = ColumnData::Str(vec![
            Some("1.0".into()),
            Some("not_a_number".into()),
            Some("3.0".into()),
        ]);
        let def = ColumnDef {
            name: "x".into(),
            column_type: ColumnType::Float64,
            nullable: false,
            unique_count: None,
        };
        let ds = make_dataset(vec![col], vec![def]);
        let report = validate(&ds).unwrap();
        let mismatch_issues: Vec<_> = report
            .issues
            .iter()
            .filter(|i| matches!(i, ValidationIssue::TypeMismatch { .. }))
            .collect();
        assert_eq!(mismatch_issues.len(), 1);
    }
}
