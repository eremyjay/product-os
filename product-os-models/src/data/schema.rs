//! Automatic schema inference from data samples.
//!
//! Examines string values in a [`DataBatch`] and determines the most
//! appropriate [`ColumnType`] for each column.

use std::collections::HashSet;

use crate::data::dataset::{ColumnData, ColumnDef, ColumnType, DataBatch, DatasetSchema};

/// Categorical detection threshold: if unique_count / total <= this, treat as Categorical.
const CATEGORICAL_RATIO_THRESHOLD: f64 = 0.05;
/// Maximum unique count for categorical classification.
const CATEGORICAL_MAX_UNIQUE: usize = 50;

/// Infer the schema from a sample batch of data.
///
/// Each column in the batch is expected to be `ColumnData::Str` (raw string
/// values). The function attempts to parse each value and determines the
/// best fitting [`ColumnType`].
///
/// # Inference Priority
///
/// 1. Try parse as `i64` -> [`ColumnType::Int64`]
/// 2. Try parse as `f64` -> [`ColumnType::Float64`]
/// 3. Check if boolean-like (`true`/`false`, `0`/`1`, `yes`/`no`) -> [`ColumnType::Bool`]
/// 4. Try parse as datetime (ISO 8601 and common formats) -> [`ColumnType::DateTime`]
/// 5. Check unique/total ratio -> [`ColumnType::Categorical`]
/// 6. Otherwise -> [`ColumnType::Text`]
///
/// # Arguments
///
/// * `batch` -- A [`DataBatch`] whose columns contain raw string data.
/// * `col_names` -- Column names corresponding to each column in the batch.
pub fn infer_schema(batch: &DataBatch, col_names: &[String]) -> DatasetSchema {
    let columns: Vec<ColumnDef> = batch
        .columns
        .iter()
        .enumerate()
        .map(|(i, col)| {
            let name = col_names
                .get(i)
                .cloned()
                .unwrap_or_else(|| format!("col_{i}"));

            let (column_type, nullable, unique_count) = infer_column(col, batch.row_count);

            ColumnDef {
                name,
                column_type,
                nullable,
                unique_count: Some(unique_count),
            }
        })
        .collect();

    DatasetSchema { columns }
}

/// Infer the type of a single column.
///
/// Returns `(ColumnType, nullable, unique_count)`.
fn infer_column(col: &ColumnData, total_rows: usize) -> (ColumnType, bool, usize) {
    let values: Vec<Option<&str>> = match col {
        ColumnData::Str(v) => v.iter().map(|s| s.as_deref()).collect(),
        ColumnData::Float64(_) => {
            return (
                ColumnType::Float64,
                has_nulls_f64(col),
                count_unique_f64(col),
            )
        }
        ColumnData::Int64(_) => {
            return (ColumnType::Int64, has_nulls_i64(col), count_unique_i64(col))
        }
        ColumnData::Bool(_) => return (ColumnType::Bool, has_nulls_bool(col), 2),
    };

    let non_null: Vec<&str> = values.iter().filter_map(|v| *v).collect();
    let nullable = non_null.len() < values.len();
    let unique: HashSet<&str> = non_null.iter().copied().collect();
    let unique_count = unique.len();

    if non_null.is_empty() {
        return (ColumnType::Unknown, true, 0);
    }

    // 1. Try Int64
    if non_null.iter().all(|s| s.parse::<i64>().is_ok()) {
        return (ColumnType::Int64, nullable, unique_count);
    }

    // 2. Try Float64
    if non_null.iter().all(|s| s.parse::<f64>().is_ok()) {
        return (ColumnType::Float64, nullable, unique_count);
    }

    // 3. Try Bool
    if non_null.iter().all(|s| {
        matches!(
            s.to_lowercase().as_str(),
            "true" | "false" | "0" | "1" | "yes" | "no"
        )
    }) {
        return (ColumnType::Bool, nullable, unique_count);
    }

    // 4. Try DateTime (ISO 8601 and common formats)
    if non_null.iter().all(|s| is_datetime_like(s)) {
        return (ColumnType::DateTime, nullable, unique_count);
    }

    // 5. Categorical: low unique count relative to total rows
    let total = total_rows.max(1) as f64;
    if unique_count <= CATEGORICAL_MAX_UNIQUE
        && (unique_count as f64 / total) <= CATEGORICAL_RATIO_THRESHOLD
    {
        return (ColumnType::Categorical, nullable, unique_count);
    }

    // 6. Text
    (ColumnType::Text, nullable, unique_count)
}

/// Check if a string looks like a datetime.
fn is_datetime_like(s: &str) -> bool {
    // ISO 8601: 2024-01-15, 2024-01-15T10:30:00, 2024-01-15T10:30:00Z
    // Common formats: 01/15/2024, 15-01-2024, Jan 15, 2024
    let s = s.trim();
    if s.len() < 8 {
        return false;
    }

    // ISO 8601 date pattern: YYYY-MM-DD
    if s.len() >= 10 {
        let bytes = s.as_bytes();
        if bytes[4] == b'-' && bytes[7] == b'-' {
            if bytes[0..4].iter().all(|b| b.is_ascii_digit())
                && bytes[5..7].iter().all(|b| b.is_ascii_digit())
                && bytes[8..10].iter().all(|b| b.is_ascii_digit())
            {
                return true;
            }
        }
    }

    // MM/DD/YYYY or DD/MM/YYYY
    if s.contains('/') {
        let parts: Vec<&str> = s.split('/').collect();
        if parts.len() == 3 && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_digit())) {
            return true;
        }
    }

    false
}

/// Check whether a Float64 column contains any null values.
fn has_nulls_f64(col: &ColumnData) -> bool {
    match col {
        ColumnData::Float64(v) => v.iter().any(|x| x.is_none()),
        _ => false,
    }
}

/// Check whether an Int64 column contains any null values.
fn has_nulls_i64(col: &ColumnData) -> bool {
    match col {
        ColumnData::Int64(v) => v.iter().any(|x| x.is_none()),
        _ => false,
    }
}

/// Check whether a Bool column contains any null values.
fn has_nulls_bool(col: &ColumnData) -> bool {
    match col {
        ColumnData::Bool(v) => v.iter().any(|x| x.is_none()),
        _ => false,
    }
}

/// Count the number of unique non-null values in a Float64 column.
fn count_unique_f64(col: &ColumnData) -> usize {
    match col {
        ColumnData::Float64(v) => {
            let set: HashSet<u64> = v.iter().filter_map(|x| x.map(|f| f.to_bits())).collect();
            set.len()
        }
        _ => 0,
    }
}

/// Count the number of unique non-null values in an Int64 column.
fn count_unique_i64(col: &ColumnData) -> usize {
    match col {
        ColumnData::Int64(v) => {
            let set: HashSet<i64> = v.iter().filter_map(|x| *x).collect();
            set.len()
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_str_col(values: &[Option<&str>]) -> ColumnData {
        ColumnData::Str(values.iter().map(|v| v.map(|s| s.to_string())).collect())
    }

    fn make_batch(cols: Vec<ColumnData>, col_names: &[&str]) -> (DataBatch, Vec<String>) {
        let row_count = cols.first().map_or(0, |c| c.len());
        let names: Vec<String> = col_names.iter().map(|s| s.to_string()).collect();
        (
            DataBatch {
                columns: cols,
                row_count,
            },
            names,
        )
    }

    #[test]
    fn test_infer_int64() {
        let col = make_str_col(&[Some("1"), Some("2"), Some("3"), Some("-10")]);
        let (batch, names) = make_batch(vec![col], &["x"]);
        let schema = infer_schema(&batch, &names);
        assert_eq!(schema.columns[0].column_type, ColumnType::Int64);
        assert!(!schema.columns[0].nullable);
    }

    #[test]
    fn test_infer_float64() {
        let col = make_str_col(&[Some("1.5"), Some("2.7"), Some("3.14")]);
        let (batch, names) = make_batch(vec![col], &["x"]);
        let schema = infer_schema(&batch, &names);
        assert_eq!(schema.columns[0].column_type, ColumnType::Float64);
    }

    #[test]
    fn test_infer_bool() {
        let col = make_str_col(&[Some("true"), Some("false"), Some("true")]);
        let (batch, names) = make_batch(vec![col], &["flag"]);
        let schema = infer_schema(&batch, &names);
        assert_eq!(schema.columns[0].column_type, ColumnType::Bool);
    }

    #[test]
    fn test_infer_datetime() {
        let col = make_str_col(&[Some("2024-01-15"), Some("2024-02-20"), Some("2024-03-25")]);
        let (batch, names) = make_batch(vec![col], &["date"]);
        let schema = infer_schema(&batch, &names);
        assert_eq!(schema.columns[0].column_type, ColumnType::DateTime);
    }

    #[test]
    fn test_infer_text() {
        // Many unique strings -> Text
        let strs: Vec<Option<String>> = (0..100)
            .map(|i| Some(format!("unique_string_{i}")))
            .collect();
        let col = ColumnData::Str(strs);
        let (batch, names) = make_batch(vec![col], &["text"]);
        let schema = infer_schema(&batch, &names);
        assert_eq!(schema.columns[0].column_type, ColumnType::Text);
    }

    #[test]
    fn test_infer_nullable() {
        let col = make_str_col(&[Some("1"), None, Some("3")]);
        let (batch, names) = make_batch(vec![col], &["x"]);
        let schema = infer_schema(&batch, &names);
        assert!(schema.columns[0].nullable);
        assert_eq!(schema.columns[0].column_type, ColumnType::Int64);
    }

    #[test]
    fn test_infer_all_null() {
        let col = make_str_col(&[None, None, None]);
        let (batch, names) = make_batch(vec![col], &["x"]);
        let schema = infer_schema(&batch, &names);
        assert_eq!(schema.columns[0].column_type, ColumnType::Unknown);
        assert!(schema.columns[0].nullable);
    }

    #[test]
    fn test_infer_mixed_int_float() {
        // Mix of integers and floats should infer as Float64
        let col = make_str_col(&[Some("1"), Some("2.5"), Some("3")]);
        let (batch, names) = make_batch(vec![col], &["x"]);
        let schema = infer_schema(&batch, &names);
        assert_eq!(schema.columns[0].column_type, ColumnType::Float64);
    }

    #[test]
    fn test_infer_categorical() {
        // Very low unique-to-total ratio with many rows
        let mut strs: Vec<Option<String>> = Vec::new();
        for i in 0..1000 {
            strs.push(Some(if i % 2 == 0 { "cat" } else { "dog" }.to_string()));
        }
        let col = ColumnData::Str(strs);
        let (batch, names) = make_batch(vec![col], &["label"]);
        let schema = infer_schema(&batch, &names);
        assert_eq!(schema.columns[0].column_type, ColumnType::Categorical);
    }

    #[test]
    fn test_is_datetime_like() {
        assert!(is_datetime_like("2024-01-15"));
        assert!(is_datetime_like("2024-01-15T10:30:00"));
        assert!(is_datetime_like("01/15/2024"));
        assert!(!is_datetime_like("hello"));
        assert!(!is_datetime_like("123"));
    }

    #[test]
    fn test_multi_column_inference() {
        let int_col = make_str_col(&[Some("1"), Some("2"), Some("3")]);
        let float_col = make_str_col(&[Some("1.1"), Some("2.2"), Some("3.3")]);
        let text_col = make_str_col(&[Some("alpha"), Some("beta"), Some("gamma")]);
        let (batch, names) = make_batch(vec![int_col, float_col, text_col], &["id", "val", "name"]);
        let schema = infer_schema(&batch, &names);
        assert_eq!(schema.columns[0].column_type, ColumnType::Int64);
        assert_eq!(schema.columns[1].column_type, ColumnType::Float64);
        assert_eq!(schema.columns[2].column_type, ColumnType::Text);
    }
}
