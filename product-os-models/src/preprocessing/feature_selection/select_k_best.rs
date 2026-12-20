//! SelectKBest: selects the top K features by a scoring function.
//!
//! Supported scoring functions:
//! - **Chi-squared (chi2)**: for non-negative features vs. categorical target
//! - **F-classification (f_classif)**: ANOVA F-value for numeric features vs. categorical target
//! - **Mutual information (mutual_info)**: estimated mutual information between features and target

use std::collections::HashMap;

use crate::core::ModelError;
use crate::data::{ColumnData, DataBatch, DatasetSchema};
use crate::preprocessing::transform::{
    assert_fitted, extract_f64_column, extract_str_column, numeric_column_indices, Transform,
};

/// Scoring function used to rank features.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScoringFunction {
    /// Chi-squared statistic.
    Chi2,
    /// ANOVA F-value for classification.
    FClassif,
    /// Mutual information estimate.
    MutualInfo,
}

/// Selects the top K features from numeric columns using a scoring function.
pub struct SelectKBest {
    /// Number of features to keep.
    pub k: usize,
    /// Scoring function to rank features.
    pub scoring: ScoringFunction,
    /// Name of the target column.
    pub target_column: String,
    /// Indices of selected columns (after fitting).
    selected_indices: Vec<usize>,
    /// Scores per numeric column (col_idx, score).
    scores: Vec<(usize, f64)>,
    fitted: bool,
}

impl SelectKBest {
    /// Create a new SelectKBest selector.
    pub fn new(k: usize, scoring: ScoringFunction, target_column: &str) -> Self {
        Self {
            k,
            scoring,
            target_column: target_column.to_string(),
            selected_indices: Vec::new(),
            scores: Vec::new(),
            fitted: false,
        }
    }
}

/// Compute chi-squared statistic between a feature column and categorical target.
fn chi2_score(feature: &[Option<f64>], target: &[Option<String>]) -> f64 {
    let mut class_sums: HashMap<String, f64> = HashMap::new();
    let mut class_counts: HashMap<String, usize> = HashMap::new();
    let mut total_sum = 0.0;
    let mut n = 0;

    for (f, t) in feature.iter().zip(target.iter()) {
        if let (Some(fv), Some(tv)) = (f, t) {
            *class_sums.entry(tv.clone()).or_default() += fv;
            *class_counts.entry(tv.clone()).or_default() += 1;
            total_sum += fv;
            n += 1;
        }
    }

    if n == 0 {
        return 0.0;
    }

    let mut chi2 = 0.0;
    for (class, observed) in &class_sums {
        let count = *class_counts.get(class).unwrap() as f64;
        let expected = total_sum * count / n as f64;
        if expected > 0.0 {
            chi2 += (observed - expected).powi(2) / expected;
        }
    }
    chi2
}

/// Compute ANOVA F-statistic between a feature column and categorical target.
fn f_classif_score(feature: &[Option<f64>], target: &[Option<String>]) -> f64 {
    let mut groups: HashMap<String, Vec<f64>> = HashMap::new();
    let mut all_values: Vec<f64> = Vec::new();

    for (f, t) in feature.iter().zip(target.iter()) {
        if let (Some(fv), Some(tv)) = (f, t) {
            groups.entry(tv.clone()).or_default().push(*fv);
            all_values.push(*fv);
        }
    }

    if groups.len() < 2 || all_values.is_empty() {
        return 0.0;
    }

    let grand_mean = all_values.iter().sum::<f64>() / all_values.len() as f64;
    let n_groups = groups.len() as f64;
    let n_total = all_values.len() as f64;

    // Between-group sum of squares.
    let ss_between: f64 = groups
        .values()
        .map(|g| {
            let mean = g.iter().sum::<f64>() / g.len() as f64;
            g.len() as f64 * (mean - grand_mean).powi(2)
        })
        .sum();

    // Within-group sum of squares.
    let ss_within: f64 = groups
        .values()
        .map(|g| {
            let mean = g.iter().sum::<f64>() / g.len() as f64;
            g.iter().map(|x| (x - mean).powi(2)).sum::<f64>()
        })
        .sum();

    let df_between = n_groups - 1.0;
    let df_within = n_total - n_groups;

    if df_within <= 0.0 || ss_within.abs() < f64::EPSILON {
        return f64::INFINITY;
    }

    (ss_between / df_between) / (ss_within / df_within)
}

/// Estimate mutual information between a feature and categorical target using
/// a simple histogram-based approach.
fn mutual_info_score(feature: &[Option<f64>], target: &[Option<String>]) -> f64 {
    // Bin the feature into a fixed number of bins.
    let n_bins = 10;
    let mut paired: Vec<(f64, String)> = Vec::new();
    for (f, t) in feature.iter().zip(target.iter()) {
        if let (Some(fv), Some(tv)) = (f, t) {
            paired.push((*fv, tv.clone()));
        }
    }

    if paired.is_empty() {
        return 0.0;
    }

    let n = paired.len() as f64;
    let min_val = paired.iter().map(|(f, _)| *f).fold(f64::INFINITY, f64::min);
    let max_val = paired
        .iter()
        .map(|(f, _)| *f)
        .fold(f64::NEG_INFINITY, f64::max);
    let range = (max_val - min_val).max(f64::EPSILON);

    // Assign bins.
    let bins: Vec<usize> = paired
        .iter()
        .map(|(f, _)| {
            let bin = ((f - min_val) / range * (n_bins as f64 - 1.0)).round() as usize;
            bin.min(n_bins - 1)
        })
        .collect();

    // Count joint and marginal distributions.
    let mut joint: HashMap<(usize, String), usize> = HashMap::new();
    let mut bin_counts: HashMap<usize, usize> = HashMap::new();
    let mut class_counts: HashMap<String, usize> = HashMap::new();

    for (i, (_, t)) in paired.iter().enumerate() {
        *joint.entry((bins[i], t.clone())).or_default() += 1;
        *bin_counts.entry(bins[i]).or_default() += 1;
        *class_counts.entry(t.clone()).or_default() += 1;
    }

    // Compute MI.
    let mut mi = 0.0;
    for ((b, c), &count) in &joint {
        let p_joint = count as f64 / n;
        let p_bin = *bin_counts.get(b).unwrap() as f64 / n;
        let p_class = *class_counts.get(c).unwrap() as f64 / n;
        if p_joint > 0.0 && p_bin > 0.0 && p_class > 0.0 {
            mi += p_joint * (p_joint / (p_bin * p_class)).ln();
        }
    }

    mi.max(0.0)
}

impl Transform for SelectKBest {
    fn name(&self) -> &str {
        "SelectKBest"
    }

    fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        let target_idx = schema.column_index(&self.target_column).ok_or_else(|| {
            ModelError::InvalidInput(format!("Target column '{}' not found", self.target_column))
        })?;

        let target_values: Vec<Option<String>> = extract_str_column(data, target_idx).or_else(
            |_| -> Result<Vec<Option<String>>, ModelError> {
                // Try to convert numeric target to string for classification.
                let f64_vals = extract_f64_column(data, target_idx)?;
                Ok(f64_vals.iter().map(|v| v.map(|x| x.to_string())).collect())
            },
        )?;

        let numeric_indices: Vec<usize> = numeric_column_indices(schema)
            .into_iter()
            .filter(|&i| i != target_idx)
            .collect();

        self.scores.clear();
        for &col_idx in &numeric_indices {
            let feature = extract_f64_column(data, col_idx)?;
            let score = match self.scoring {
                ScoringFunction::Chi2 => chi2_score(&feature, &target_values),
                ScoringFunction::FClassif => f_classif_score(&feature, &target_values),
                ScoringFunction::MutualInfo => mutual_info_score(&feature, &target_values),
            };
            self.scores.push((col_idx, score));
        }

        // Sort by score descending.
        self.scores
            .sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

        // Select top K + any non-numeric columns.
        let top_k: std::collections::HashSet<usize> =
            self.scores.iter().take(self.k).map(|(i, _)| *i).collect();

        let numeric_set: std::collections::HashSet<usize> =
            numeric_indices.iter().cloned().collect();

        self.selected_indices = (0..data.columns.len())
            .filter(|i| {
                if *i == target_idx {
                    true // Always keep target.
                } else if numeric_set.contains(i) {
                    top_k.contains(i)
                } else {
                    true // Keep non-numeric columns.
                }
            })
            .collect();

        self.fitted = true;
        Ok(())
    }

    fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        assert_fitted(self)?;

        let columns: Vec<ColumnData> = self
            .selected_indices
            .iter()
            .filter_map(|&i| data.columns.get(i).cloned())
            .collect();

        Ok(DataBatch {
            columns,
            row_count: data.row_count,
        })
    }

    fn is_fitted(&self) -> bool {
        self.fitted
    }

    fn to_json(&self) -> Result<serde_json::Value, ModelError> {
        let scoring_str = match self.scoring {
            ScoringFunction::Chi2 => "chi2",
            ScoringFunction::FClassif => "f_classif",
            ScoringFunction::MutualInfo => "mutual_info",
        };
        Ok(serde_json::json!({
            "type": "SelectKBest",
            "k": self.k,
            "scoring": scoring_str,
            "target_column": self.target_column,
            "selected_indices": self.selected_indices,
            "scores": self.scores,
            "fitted": self.fitted,
        }))
    }

    fn from_json(json: &serde_json::Value) -> Result<Box<dyn Transform>, ModelError> {
        let k = json.get("k").and_then(|v| v.as_u64()).unwrap_or(10) as usize;
        let scoring = match json
            .get("scoring")
            .and_then(|v| v.as_str())
            .unwrap_or("f_classif")
        {
            "chi2" => ScoringFunction::Chi2,
            "mutual_info" => ScoringFunction::MutualInfo,
            _ => ScoringFunction::FClassif,
        };
        let target_column = json
            .get("target_column")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let selected_indices: Vec<usize> = serde_json::from_value(
            json.get("selected_indices")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let scores: Vec<(usize, f64)> = serde_json::from_value(
            json.get("scores")
                .cloned()
                .unwrap_or(serde_json::Value::Array(vec![])),
        )?;
        let fitted = json
            .get("fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        Ok(Box::new(SelectKBest {
            k,
            scoring,
            target_column,
            selected_indices,
            scores,
            fitted,
        }))
    }
}
