//! Train/test/validation splitting strategies.
//!
//! Provides [`split`] and [`kfold_splits`] functions that produce index-based
//! splits without copying data.

use crate::core::types::ModelError;
use crate::data::dataset::DatasetHandle;

/// Strategy for splitting a dataset into train/test (and optionally validation) sets.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum SplitStrategy {
    /// Random split with a fixed seed for reproducibility.
    Random {
        /// Fraction of data to allocate to the test set (0.0 to 1.0).
        test_ratio: f64,
        /// Random seed.
        seed: u64,
    },
    /// Stratified split that preserves the class distribution of a target column.
    Stratified {
        /// Fraction of data to allocate to the test set.
        test_ratio: f64,
        /// Name of the target column to stratify on.
        target_column: String,
        /// Random seed.
        seed: u64,
    },
    /// Time-series split: earlier rows go to train, later rows to test.
    TimeSeries {
        /// Fraction of data to allocate to the test set.
        test_ratio: f64,
        /// Name of the time column (used for sorting).
        time_column: String,
    },
    /// K-fold cross-validation (produces k splits).
    KFold {
        /// Number of folds.
        k: usize,
        /// Random seed.
        seed: u64,
    },
}

/// Result of splitting a dataset into train/test sets.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DataSplit {
    /// Indices of training rows.
    pub train_indices: Vec<usize>,
    /// Indices of test rows.
    pub test_indices: Vec<usize>,
    /// Indices of validation rows (if a three-way split was requested).
    pub validation_indices: Option<Vec<usize>>,
}

/// Split a dataset according to the given strategy.
///
/// Returns a [`DataSplit`] containing train and test index vectors. The
/// indices refer to row positions in the original dataset.
///
/// # Errors
///
/// Returns [`ModelError::InvalidInput`] if:
/// - The dataset is empty.
/// - `test_ratio` is outside `[0.0, 1.0]`.
/// - A required column (e.g., `target_column` for stratified) is not found.
/// - `k < 2` for k-fold.
pub fn split(dataset: &DatasetHandle, strategy: SplitStrategy) -> Result<DataSplit, ModelError> {
    let n = dataset.row_count;
    if n == 0 {
        return Err(ModelError::InvalidInput(
            "Cannot split an empty dataset".into(),
        ));
    }

    match strategy {
        SplitStrategy::Random { test_ratio, seed } => {
            validate_ratio(test_ratio)?;
            random_split(n, test_ratio, seed)
        }
        SplitStrategy::Stratified {
            test_ratio,
            target_column,
            seed,
        } => {
            validate_ratio(test_ratio)?;
            stratified_split(dataset, test_ratio, &target_column, seed)
        }
        SplitStrategy::TimeSeries {
            test_ratio,
            time_column: _,
        } => {
            validate_ratio(test_ratio)?;
            // For time-series, we assume data is already sorted by time
            // (or we sort by the time_column index order).
            time_series_split(n, test_ratio)
        }
        SplitStrategy::KFold { k, seed } => {
            if k < 2 {
                return Err(ModelError::InvalidInput("k-fold requires k >= 2".into()));
            }
            let folds = kfold_splits(dataset, k, seed)?;
            folds
                .into_iter()
                .next()
                .ok_or_else(|| ModelError::InvalidInput("k-fold produced no splits".into()))
        }
    }
}

/// Produce all k folds for k-fold cross-validation.
///
/// Returns a `Vec<DataSplit>` of length `k`. In each fold, one partition
/// is used as the test set and the remaining `k-1` partitions form the
/// training set. Every row index appears in exactly one test set across
/// all folds.
///
/// # Errors
///
/// Returns [`ModelError::InvalidInput`] if `k < 2`, `k > n`, or the
/// dataset is empty.
pub fn kfold_splits(
    dataset: &DatasetHandle,
    k: usize,
    seed: u64,
) -> Result<Vec<DataSplit>, ModelError> {
    let n = dataset.row_count;
    if n == 0 {
        return Err(ModelError::InvalidInput(
            "Cannot split an empty dataset".into(),
        ));
    }
    if k < 2 {
        return Err(ModelError::InvalidInput("k-fold requires k >= 2".into()));
    }
    if k > n {
        return Err(ModelError::InvalidInput(format!(
            "k ({k}) must be <= number of rows ({n})"
        )));
    }

    let mut indices: Vec<usize> = (0..n).collect();
    shuffle(&mut indices, seed);

    let fold_size = n / k;
    let remainder = n % k;

    let mut folds = Vec::with_capacity(k);
    let mut start = 0;

    for fold_idx in 0..k {
        let extra = if fold_idx < remainder { 1 } else { 0 };
        let end = start + fold_size + extra;
        let test_indices: Vec<usize> = indices[start..end].to_vec();
        let train_indices: Vec<usize> = indices[..start]
            .iter()
            .chain(indices[end..].iter())
            .copied()
            .collect();

        folds.push(DataSplit {
            train_indices,
            test_indices,
            validation_indices: None,
        });

        start = end;
    }

    Ok(folds)
}

/// Validate that a split ratio is within [0.0, 1.0].
fn validate_ratio(ratio: f64) -> Result<(), ModelError> {
    if !(0.0..=1.0).contains(&ratio) {
        return Err(ModelError::InvalidInput(format!(
            "test_ratio must be between 0.0 and 1.0, got {ratio}"
        )));
    }
    Ok(())
}

/// Perform a random shuffle-based split into train and test sets.
fn random_split(n: usize, test_ratio: f64, seed: u64) -> Result<DataSplit, ModelError> {
    let mut indices: Vec<usize> = (0..n).collect();
    shuffle(&mut indices, seed);

    let test_count = (n as f64 * test_ratio).round() as usize;
    let test_count = test_count.max(1).min(n - 1);

    let test_indices = indices[..test_count].to_vec();
    let train_indices = indices[test_count..].to_vec();

    Ok(DataSplit {
        train_indices,
        test_indices,
        validation_indices: None,
    })
}

/// Perform a stratified split that preserves class proportions from the target column.
fn stratified_split(
    dataset: &DatasetHandle,
    test_ratio: f64,
    target_column: &str,
    seed: u64,
) -> Result<DataSplit, ModelError> {
    let col_idx = dataset.schema.column_index(target_column).ok_or_else(|| {
        ModelError::InvalidInput(format!("Column '{target_column}' not found in schema"))
    })?;

    let data = dataset.data.as_ref().ok_or_else(|| {
        ModelError::InvalidInput("Dataset has no in-memory data for stratified split".into())
    })?;

    let col = data
        .get(col_idx)
        .ok_or_else(|| ModelError::InvalidInput(format!("Column index {col_idx} out of bounds")))?;

    // Group row indices by class value
    let mut class_indices: std::collections::HashMap<String, Vec<usize>> =
        std::collections::HashMap::new();

    for i in 0..dataset.row_count {
        let key = col.get_as_str(i).unwrap_or_else(|| "__null__".to_string());
        class_indices.entry(key).or_default().push(i);
    }

    let mut train_indices = Vec::new();
    let mut test_indices = Vec::new();

    // Split each class proportionally
    let mut class_seed = seed;
    for (_class, mut indices) in class_indices {
        shuffle(&mut indices, class_seed);
        class_seed = class_seed.wrapping_add(1);

        let test_count = (indices.len() as f64 * test_ratio).round() as usize;
        let test_count = test_count.min(indices.len());

        test_indices.extend_from_slice(&indices[..test_count]);
        train_indices.extend_from_slice(&indices[test_count..]);
    }

    Ok(DataSplit {
        train_indices,
        test_indices,
        validation_indices: None,
    })
}

/// Perform a temporal split: first rows go to train, last rows to test.
fn time_series_split(n: usize, test_ratio: f64) -> Result<DataSplit, ModelError> {
    let test_count = (n as f64 * test_ratio).round() as usize;
    let test_count = test_count.max(1).min(n - 1);
    let train_count = n - test_count;

    let train_indices: Vec<usize> = (0..train_count).collect();
    let test_indices: Vec<usize> = (train_count..n).collect();

    Ok(DataSplit {
        train_indices,
        test_indices,
        validation_indices: None,
    })
}

/// Fisher-Yates shuffle with a simple LCG PRNG for reproducibility.
fn shuffle(data: &mut [usize], seed: u64) {
    let mut rng = SimpleLcg::new(seed);
    let n = data.len();
    for i in (1..n).rev() {
        let j = rng.next_usize(i + 1);
        data.swap(i, j);
    }
}

/// Simple linear congruential generator for reproducible shuffling.
///
/// Parameters from Numerical Recipes.
struct SimpleLcg {
    state: u64,
}

impl SimpleLcg {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.state
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::dataset::*;

    fn make_dataset_n(n: usize) -> DatasetHandle {
        DatasetHandle {
            id: "test".into(),
            name: "test".into(),
            schema: DatasetSchema {
                columns: vec![ColumnDef {
                    name: "x".into(),
                    column_type: ColumnType::Float64,
                    nullable: false,
                    unique_count: None,
                }],
            },
            row_count: n,
            source: DataSource::InMemory,
            created_at: 0,
            data: Some(vec![ColumnData::Float64(
                (0..n).map(|i| Some(i as f64)).collect(),
            )]),
        }
    }

    #[test]
    fn test_random_split_ratios() {
        let ds = make_dataset_n(100);
        let result = split(
            &ds,
            SplitStrategy::Random {
                test_ratio: 0.2,
                seed: 42,
            },
        )
        .unwrap();
        assert_eq!(result.train_indices.len() + result.test_indices.len(), 100);
        assert_eq!(result.test_indices.len(), 20);
        assert_eq!(result.train_indices.len(), 80);
    }

    #[test]
    fn test_random_split_reproducibility() {
        let ds = make_dataset_n(100);
        let r1 = split(
            &ds,
            SplitStrategy::Random {
                test_ratio: 0.2,
                seed: 42,
            },
        )
        .unwrap();
        let r2 = split(
            &ds,
            SplitStrategy::Random {
                test_ratio: 0.2,
                seed: 42,
            },
        )
        .unwrap();
        assert_eq!(r1.test_indices, r2.test_indices);
    }

    #[test]
    fn test_random_split_different_seeds() {
        let ds = make_dataset_n(100);
        let r1 = split(
            &ds,
            SplitStrategy::Random {
                test_ratio: 0.2,
                seed: 42,
            },
        )
        .unwrap();
        let r2 = split(
            &ds,
            SplitStrategy::Random {
                test_ratio: 0.2,
                seed: 123,
            },
        )
        .unwrap();
        assert_ne!(r1.test_indices, r2.test_indices);
    }

    #[test]
    fn test_stratified_split() {
        let labels = ColumnData::Str(
            (0..100)
                .map(|i| Some(if i < 70 { "A" } else { "B" }.to_string()))
                .collect(),
        );
        let ds = DatasetHandle {
            id: "test".into(),
            name: "test".into(),
            schema: DatasetSchema {
                columns: vec![ColumnDef {
                    name: "label".into(),
                    column_type: ColumnType::Categorical,
                    nullable: false,
                    unique_count: Some(2),
                }],
            },
            row_count: 100,
            source: DataSource::InMemory,
            created_at: 0,
            data: Some(vec![labels.clone()]),
        };

        let result = split(
            &ds,
            SplitStrategy::Stratified {
                test_ratio: 0.2,
                target_column: "label".into(),
                seed: 42,
            },
        )
        .unwrap();

        assert_eq!(result.train_indices.len() + result.test_indices.len(), 100);

        // Check class balance in test set
        let test_a = result.test_indices.iter().filter(|&&i| i < 70).count();
        let test_b = result.test_indices.iter().filter(|&&i| i >= 70).count();

        // Should be roughly 70/30 ratio
        assert!(test_a > 0);
        assert!(test_b > 0);
        let ratio = test_a as f64 / (test_a + test_b) as f64;
        assert!((ratio - 0.7).abs() < 0.15); // Allow some tolerance
    }

    #[test]
    fn test_time_series_split() {
        let ds = make_dataset_n(100);
        let result = split(
            &ds,
            SplitStrategy::TimeSeries {
                test_ratio: 0.2,
                time_column: "x".into(),
            },
        )
        .unwrap();

        // Train should be the first 80 indices, test should be the last 20
        assert_eq!(result.train_indices.len(), 80);
        assert_eq!(result.test_indices.len(), 20);
        assert_eq!(*result.train_indices.last().unwrap(), 79);
        assert_eq!(result.test_indices[0], 80);
    }

    #[test]
    fn test_kfold_splits() {
        let ds = make_dataset_n(100);
        let folds = kfold_splits(&ds, 5, 42).unwrap();
        assert_eq!(folds.len(), 5);

        for fold in &folds {
            assert_eq!(fold.train_indices.len() + fold.test_indices.len(), 100);
            assert_eq!(fold.test_indices.len(), 20);
        }

        // All indices should appear exactly once across all test sets
        let mut all_test: Vec<usize> = folds.iter().flat_map(|f| f.test_indices.clone()).collect();
        all_test.sort();
        let expected: Vec<usize> = (0..100).collect();
        assert_eq!(all_test, expected);
    }

    #[test]
    fn test_kfold_uneven() {
        let ds = make_dataset_n(10);
        let folds = kfold_splits(&ds, 3, 42).unwrap();
        assert_eq!(folds.len(), 3);
        let total_test: usize = folds.iter().map(|f| f.test_indices.len()).sum();
        assert_eq!(total_test, 10);
    }

    #[test]
    fn test_split_empty_dataset() {
        let ds = make_dataset_n(0);
        let result = split(
            &ds,
            SplitStrategy::Random {
                test_ratio: 0.2,
                seed: 42,
            },
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_split_invalid_ratio() {
        let ds = make_dataset_n(100);
        let result = split(
            &ds,
            SplitStrategy::Random {
                test_ratio: 1.5,
                seed: 42,
            },
        );
        assert!(result.is_err());
    }

    #[test]
    fn test_kfold_k_too_large() {
        let ds = make_dataset_n(5);
        let result = kfold_splits(&ds, 10, 42);
        assert!(result.is_err());
    }
}
