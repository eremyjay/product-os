#![cfg(feature = "preprocessing")]
//! Preprocessing module tests.
//!
//! Covers individual transforms (numeric, categorical, imputation,
//! feature selection, text) and pipeline composition + serialization.

use product_os_models::data::{ColumnData, ColumnDef, ColumnType, DataBatch, DatasetSchema};
use product_os_models::preprocessing::feature_selection::select_k_best::ScoringFunction;
use product_os_models::preprocessing::transform::Transform;
use product_os_models::preprocessing::*;

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Build a `DatasetSchema` from (name, column_type) pairs.
fn schema(cols: &[(&str, ColumnType)]) -> DatasetSchema {
    DatasetSchema {
        columns: cols
            .iter()
            .map(|(name, ct)| ColumnDef {
                name: name.to_string(),
                column_type: *ct,
                nullable: true,
                unique_count: None,
            })
            .collect(),
    }
}

/// Convenience: create a `DataBatch` from column data.
fn batch(columns: Vec<ColumnData>, row_count: usize) -> DataBatch {
    DataBatch { columns, row_count }
}

fn f64_col(vals: &[f64]) -> ColumnData {
    ColumnData::Float64(vals.iter().map(|v| Some(*v)).collect())
}

fn f64_col_nullable(vals: &[Option<f64>]) -> ColumnData {
    ColumnData::Float64(vals.to_vec())
}

fn str_col(vals: &[&str]) -> ColumnData {
    ColumnData::Str(vals.iter().map(|v| Some(v.to_string())).collect())
}

fn str_col_nullable(vals: &[Option<&str>]) -> ColumnData {
    ColumnData::Str(vals.iter().map(|v| v.map(|s| s.to_string())).collect())
}

/// Extract f64 values from a ColumnData (unwrapping Options, converting Int64).
fn col_f64(col: &ColumnData) -> Vec<f64> {
    match col {
        ColumnData::Float64(v) => v.iter().map(|x| x.unwrap()).collect(),
        ColumnData::Int64(v) => v.iter().map(|x| x.unwrap() as f64).collect(),
        _ => panic!("expected Float64 or Int64 column"),
    }
}

fn approx_eq(a: f64, b: f64, eps: f64) -> bool {
    (a - b).abs() < eps
}

// =========================================================================
// Numeric transforms
// =========================================================================

#[test]
fn test_standard_scaler_fit_transform() {
    let data = batch(vec![f64_col(&[1.0, 2.0, 3.0, 4.0, 5.0])], 5);
    let s = schema(&[("x", ColumnType::Float64)]);

    let mut scaler = StandardScaler::new();
    assert!(!scaler.is_fitted());

    let result = scaler.fit_transform(&data, &s).unwrap();
    assert!(scaler.is_fitted());

    let vals = col_f64(&result.columns[0]);
    // Mean should be ~0 after standardization.
    let mean: f64 = vals.iter().sum::<f64>() / vals.len() as f64;
    assert!(approx_eq(mean, 0.0, 1e-10));
}

#[test]
fn test_standard_scaler_serialization() {
    let data = batch(vec![f64_col(&[10.0, 20.0, 30.0])], 3);
    let s = schema(&[("x", ColumnType::Float64)]);

    let mut scaler = StandardScaler::new();
    scaler.fit(&data, &s).unwrap();

    let json = scaler.to_json().unwrap();
    let restored = StandardScaler::from_json(&json).unwrap();
    assert!(restored.is_fitted());

    // Restored transform should produce same result.
    let r1 = scaler.transform(&data).unwrap();
    let r2 = restored.transform(&data).unwrap();
    let v1 = col_f64(&r1.columns[0]);
    let v2 = col_f64(&r2.columns[0]);
    for (a, b) in v1.iter().zip(v2.iter()) {
        assert!(approx_eq(*a, *b, 1e-12));
    }
}

#[test]
fn test_minmax_scaler() {
    let data = batch(vec![f64_col(&[0.0, 5.0, 10.0])], 3);
    let s = schema(&[("x", ColumnType::Float64)]);

    let mut scaler = MinMaxScaler::new();
    let result = scaler.fit_transform(&data, &s).unwrap();

    let vals = col_f64(&result.columns[0]);
    assert!(approx_eq(vals[0], 0.0, 1e-12));
    assert!(approx_eq(vals[1], 0.5, 1e-12));
    assert!(approx_eq(vals[2], 1.0, 1e-12));
}

#[test]
fn test_robust_scaler() {
    let data = batch(vec![f64_col(&[1.0, 2.0, 3.0, 4.0, 100.0])], 5);
    let s = schema(&[("x", ColumnType::Float64)]);

    let mut scaler = RobustScaler::new();
    let result = scaler.fit_transform(&data, &s).unwrap();
    assert_eq!(result.columns.len(), 1);
    assert_eq!(result.row_count, 5);
    let vals = col_f64(&result.columns[0]);
    assert_eq!(vals.len(), 5);
}

#[test]
fn test_normalizer() {
    let data = batch(vec![f64_col(&[3.0, 4.0])], 2);
    let s = schema(&[("x", ColumnType::Float64)]);

    let mut norm = Normalizer::new();
    let result = norm.fit_transform(&data, &s).unwrap();
    let vals = col_f64(&result.columns[0]);
    assert_eq!(vals.len(), 2);
}

#[test]
fn test_log_transform() {
    let data = batch(vec![f64_col(&[0.0, 1.0, 9.0])], 3);
    let s = schema(&[("x", ColumnType::Float64)]);

    let mut lt = LogTransform::new();
    let result = lt.fit_transform(&data, &s).unwrap();
    let vals = col_f64(&result.columns[0]);
    // Default mode is Log1p
    assert!(approx_eq(vals[0], 0.0_f64.ln_1p(), 1e-12));
    assert!(approx_eq(vals[1], 1.0_f64.ln_1p(), 1e-12));
    assert!(approx_eq(vals[2], 9.0_f64.ln_1p(), 1e-12));
}

#[test]
fn test_polynomial_features_degree2() {
    let data = batch(vec![f64_col(&[2.0, 3.0]), f64_col(&[4.0, 5.0])], 2);
    let s = schema(&[("a", ColumnType::Float64), ("b", ColumnType::Float64)]);

    let mut poly = PolynomialFeatures::new(2);
    let result = poly.fit_transform(&data, &s).unwrap();
    // degree 2 with 2 features: a, b, a^2, a*b, b^2 = 5 columns
    assert_eq!(result.columns.len(), 5);
}

// =========================================================================
// Categorical transforms
// =========================================================================

#[test]
fn test_one_hot_encoder() {
    let data = batch(vec![str_col(&["red", "green", "blue", "red"])], 4);
    let s = schema(&[("color", ColumnType::Categorical)]);

    let mut ohe = OneHotEncoder::new();
    let result = ohe.fit_transform(&data, &s).unwrap();
    // 3 unique categories => 3 binary columns.
    assert_eq!(result.columns.len(), 3);
    assert_eq!(result.row_count, 4);
}

#[test]
fn test_label_encoder() {
    let data = batch(vec![str_col(&["cat", "dog", "cat", "bird"])], 4);
    let s = schema(&[("animal", ColumnType::Categorical)]);

    let mut le = LabelEncoder::new();
    let result = le.fit_transform(&data, &s).unwrap();
    // Single column of integer labels.
    assert_eq!(result.columns.len(), 1);
    let vals = col_f64(&result.columns[0]);
    // "cat" rows should have same label.
    assert!(approx_eq(vals[0], vals[2], 1e-12));
    // "dog" != "cat"
    assert!(!approx_eq(vals[0], vals[1], 1e-12));
}

#[test]
fn test_ordinal_encoder() {
    let data = batch(vec![str_col(&["low", "medium", "high", "low"])], 4);
    let s = schema(&[("level", ColumnType::Categorical)]);

    let mut enc = OrdinalEncoder::new();
    let result = enc.fit_transform(&data, &s).unwrap();
    let vals = col_f64(&result.columns[0]);
    // Ordinal encoder assigns numeric labels; same input -> same output.
    assert!(approx_eq(vals[0], vals[3], 1e-12));
}

#[test]
fn test_target_encoder() {
    let data = batch(
        vec![
            str_col(&["a", "b", "a", "b", "a", "b"]),
            f64_col(&[10.0, 20.0, 12.0, 22.0, 11.0, 21.0]),
        ],
        6,
    );
    let s = schema(&[
        ("category", ColumnType::Categorical),
        ("target", ColumnType::Float64),
    ]);

    let mut te = TargetEncoder::new("target", 1.0);
    let result = te.fit_transform(&data, &s).unwrap();
    // Replaces category column in-place; both columns remain.
    assert_eq!(result.columns.len(), 2);
    let vals = col_f64(&result.columns[0]);
    assert_eq!(vals.len(), 6);
}

#[test]
fn test_one_hot_serialization() {
    let data = batch(vec![str_col(&["x", "y", "z"])], 3);
    let s = schema(&[("c", ColumnType::Categorical)]);

    let mut ohe = OneHotEncoder::new();
    ohe.fit(&data, &s).unwrap();

    let json = ohe.to_json().unwrap();
    let restored = OneHotEncoder::from_json(&json).unwrap();

    let r1 = ohe.transform(&data).unwrap();
    let r2 = restored.transform(&data).unwrap();
    assert_eq!(r1.columns.len(), r2.columns.len());
}

// =========================================================================
// Imputation transforms
// =========================================================================

#[test]
fn test_mean_imputer() {
    let data = batch(
        vec![f64_col_nullable(&[
            Some(1.0),
            None,
            Some(3.0),
            None,
            Some(5.0),
        ])],
        5,
    );
    let s = schema(&[("x", ColumnType::Float64)]);

    let mut imp = MeanImputer::new();
    let result = imp.fit_transform(&data, &s).unwrap();
    let vals = col_f64(&result.columns[0]);
    // mean of non-null = (1+3+5)/3 = 3.0
    assert!(approx_eq(vals[1], 3.0, 1e-12));
    assert!(approx_eq(vals[3], 3.0, 1e-12));
}

#[test]
fn test_median_imputer() {
    let data = batch(
        vec![f64_col_nullable(&[Some(1.0), None, Some(5.0), Some(3.0)])],
        4,
    );
    let s = schema(&[("x", ColumnType::Float64)]);

    let mut imp = MedianImputer::new();
    let result = imp.fit_transform(&data, &s).unwrap();
    let vals = col_f64(&result.columns[0]);
    // sorted non-null: [1, 3, 5], median = 3
    assert!(approx_eq(vals[1], 3.0, 1e-12));
}

#[test]
fn test_mode_imputer() {
    let data = batch(
        vec![str_col_nullable(&[Some("a"), Some("b"), Some("a"), None])],
        4,
    );
    let s = schema(&[("x", ColumnType::Categorical)]);

    let mut imp = ModeImputer::new();
    let result = imp.fit_transform(&data, &s).unwrap();
    // The mode for strings is "a".
    match &result.columns[0] {
        ColumnData::Str(v) => {
            assert_eq!(v[3].as_deref(), Some("a"));
        }
        _ => panic!("expected Str column"),
    }
}

#[test]
fn test_constant_imputer() {
    let data = batch(vec![f64_col_nullable(&[Some(1.0), None, Some(3.0)])], 3);
    let s = schema(&[("x", ColumnType::Float64)]);

    let mut imp = ConstantImputer::new(99.0, "N/A");
    let result = imp.fit_transform(&data, &s).unwrap();
    let vals = col_f64(&result.columns[0]);
    assert!(approx_eq(vals[1], 99.0, 1e-12));
}

#[test]
fn test_knn_imputer() {
    let data = batch(
        vec![
            f64_col_nullable(&[Some(1.0), Some(2.0), None, Some(4.0), Some(5.0)]),
            f64_col(&[10.0, 20.0, 30.0, 40.0, 50.0]),
        ],
        5,
    );
    let s = schema(&[("x", ColumnType::Float64), ("y", ColumnType::Float64)]);

    let mut imp = KnnImputer::new(2);
    let result = imp.fit_transform(&data, &s).unwrap();
    // Verify it doesn't panic and fills the missing value.
    match &result.columns[0] {
        ColumnData::Float64(v) => assert!(v[2].is_some()),
        _ => panic!("expected Float64"),
    }
}

// =========================================================================
// Feature selection
// =========================================================================

#[test]
fn test_variance_threshold() {
    let data = batch(
        vec![
            f64_col(&[1.0, 2.0, 3.0, 4.0, 5.0]), // high variance
            f64_col(&[1.0, 1.0, 1.0, 1.0, 1.0]), // zero variance
        ],
        5,
    );
    let s = schema(&[
        ("high_var", ColumnType::Float64),
        ("zero_var", ColumnType::Float64),
    ]);

    let mut vt = VarianceThreshold::new(0.01);
    let result = vt.fit_transform(&data, &s).unwrap();
    // Zero variance column should be removed.
    assert_eq!(result.columns.len(), 1);
}

#[test]
fn test_select_k_best() {
    let data = batch(
        vec![
            f64_col(&[1.0, 2.0, 3.0, 4.0, 5.0]),
            f64_col(&[5.0, 4.0, 3.0, 2.0, 1.0]),
            f64_col(&[1.0, 1.0, 1.0, 1.0, 1.0]),
            f64_col(&[0.0, 0.0, 1.0, 1.0, 1.0]), // target
        ],
        5,
    );
    let s = schema(&[
        ("a", ColumnType::Float64),
        ("b", ColumnType::Float64),
        ("c", ColumnType::Float64),
        ("target", ColumnType::Float64),
    ]);

    let mut sk = SelectKBest::new(2, ScoringFunction::FClassif, "target");
    let result = sk.fit_transform(&data, &s).unwrap();
    // Should select 2 best features.
    assert!(result.columns.len() >= 2);
}

#[test]
fn test_correlation_filter() {
    // Two perfectly correlated columns + one independent.
    let data = batch(
        vec![
            f64_col(&[1.0, 2.0, 3.0, 4.0, 5.0]),
            f64_col(&[2.0, 4.0, 6.0, 8.0, 10.0]), // corr=1.0 with col0
            f64_col(&[5.0, 3.0, 1.0, 4.0, 2.0]),  // independent
        ],
        5,
    );
    let s = schema(&[
        ("a", ColumnType::Float64),
        ("b", ColumnType::Float64),
        ("c", ColumnType::Float64),
    ]);

    let mut cf = CorrelationFilter::new(0.95);
    let result = cf.fit_transform(&data, &s).unwrap();
    // Should remove one of the perfectly correlated columns.
    assert_eq!(result.columns.len(), 2);
}

// =========================================================================
// Text transforms
// =========================================================================

#[test]
fn test_count_vectorizer() {
    let data = batch(
        vec![str_col(&["hello world", "world of code", "hello code"])],
        3,
    );
    let s = schema(&[("text", ColumnType::Text)]);

    let mut cv = CountVectorizer::new();
    let result = cv.fit_transform(&data, &s).unwrap();
    // Stopwords like "of" are removed; remaining: hello, world, code = 3 columns.
    assert!(result.columns.len() >= 3);
    assert_eq!(result.row_count, 3);
}

#[test]
fn test_tfidf_vectorizer() {
    let data = batch(
        vec![str_col(&["the cat sat", "the dog ran", "cat and dog"])],
        3,
    );
    let s = schema(&[("text", ColumnType::Text)]);

    let mut tfidf = TfidfVectorizer::new();
    let result = tfidf.fit_transform(&data, &s).unwrap();
    assert!(result.columns.len() >= 2);
    assert_eq!(result.row_count, 3);
}

#[test]
fn test_text_tokenizer() {
    let data = batch(vec![str_col(&["Hello World!", "Rust is GREAT"])], 2);
    let s = schema(&[("text", ColumnType::Text)]);

    let mut tok = TextTokenizer::new();
    let result = tok.fit_transform(&data, &s).unwrap();
    // Tokenizer outputs a string column with tokens joined.
    assert_eq!(result.columns.len(), 1);
    match &result.columns[0] {
        ColumnData::Str(v) => {
            assert!(v[0].as_ref().unwrap().contains("hello"));
            assert!(v[0].as_ref().unwrap().contains("world"));
        }
        _ => panic!("expected Str column"),
    }
}

#[test]
fn test_count_vectorizer_serialization() {
    let data = batch(vec![str_col(&["a b c", "b c d"])], 2);
    let s = schema(&[("text", ColumnType::Text)]);

    let mut cv = CountVectorizer::new();
    cv.fit(&data, &s).unwrap();

    let json = cv.to_json().unwrap();
    let restored = CountVectorizer::from_json(&json).unwrap();

    let r1 = cv.transform(&data).unwrap();
    let r2 = restored.transform(&data).unwrap();
    assert_eq!(r1.columns.len(), r2.columns.len());
}

// =========================================================================
// Pipeline
// =========================================================================

#[test]
fn test_pipeline_fit_transform() {
    let data = batch(
        vec![f64_col_nullable(&[Some(1.0), None, Some(3.0), Some(4.0)])],
        4,
    );
    let s = schema(&[("x", ColumnType::Float64)]);

    let mut pipeline = Pipeline::new("test");
    pipeline
        .add_step("impute", Box::new(MeanImputer::new()))
        .add_step("scale", Box::new(StandardScaler::new()));

    assert!(!pipeline.is_fitted());
    assert_eq!(pipeline.len(), 2);

    let result = pipeline.fit_transform(&data, &s).unwrap();
    assert!(pipeline.is_fitted());
    assert_eq!(result.row_count, 4);

    // All values should be present (imputation filled the None).
    let vals = col_f64(&result.columns[0]);
    assert_eq!(vals.len(), 4);
}

#[test]
fn test_pipeline_serialization_roundtrip() {
    let data = batch(vec![f64_col_nullable(&[Some(1.0), None, Some(5.0)])], 3);
    let s = schema(&[("x", ColumnType::Float64)]);

    let mut pipeline = Pipeline::new("roundtrip_test");
    pipeline
        .add_step("impute", Box::new(MeanImputer::new()))
        .add_step("scale", Box::new(MinMaxScaler::new()));

    pipeline.fit(&data, &s).unwrap();

    // Save and reload.
    let json = pipeline.save().unwrap();
    let loaded = Pipeline::load(&json).unwrap();
    assert!(loaded.is_fitted());

    // Both should produce the same output.
    let r1 = pipeline.transform(&data).unwrap();
    let r2 = loaded.transform(&data).unwrap();
    let v1 = col_f64(&r1.columns[0]);
    let v2 = col_f64(&r2.columns[0]);
    for (a, b) in v1.iter().zip(v2.iter()) {
        assert!(approx_eq(*a, *b, 1e-12));
    }
}

#[test]
fn test_pipeline_unfitted_transform_error() {
    let data = batch(vec![f64_col(&[1.0, 2.0])], 2);

    let mut pipeline = Pipeline::new("unfitted");
    pipeline.add_step("scale", Box::new(StandardScaler::new()));
    let result = pipeline.transform(&data);
    assert!(result.is_err());
}

#[test]
fn test_pipeline_step_names() {
    let mut pipeline = Pipeline::new("named");
    pipeline
        .add_step("step_a", Box::new(MeanImputer::new()))
        .add_step("step_b", Box::new(StandardScaler::new()));
    assert_eq!(pipeline.step_names(), vec!["step_a", "step_b"]);
}

#[test]
fn test_available_transforms_list() {
    let transforms = pipeline::available_transforms();
    assert!(transforms.len() >= 21);
    assert!(transforms.contains(&"StandardScaler"));
    assert!(transforms.contains(&"OneHotEncoder"));
    assert!(transforms.contains(&"MeanImputer"));
    assert!(transforms.contains(&"VarianceThreshold"));
    assert!(transforms.contains(&"TfidfVectorizer"));
}

// =========================================================================
// Edge cases
// =========================================================================

#[test]
fn test_transform_before_fit_errors() {
    let data = batch(vec![f64_col(&[1.0, 2.0, 3.0])], 3);

    let scaler = StandardScaler::new();
    assert!(scaler.transform(&data).is_err());
    assert!(!scaler.is_fitted());
}

#[test]
fn test_empty_data() {
    let data = batch(vec![ColumnData::Float64(vec![])], 0);
    let s = schema(&[("x", ColumnType::Float64)]);

    let mut scaler = StandardScaler::new();
    // Fitting on empty data may error or produce degenerate state -- just don't panic.
    let _ = scaler.fit(&data, &s);
}

#[test]
fn test_single_value_column() {
    let data = batch(vec![f64_col(&[42.0])], 1);
    let s = schema(&[("x", ColumnType::Float64)]);

    let mut scaler = StandardScaler::new();
    let _ = scaler.fit_transform(&data, &s);
    // std = 0 is a degenerate case -- implementation may output 0.0 or NaN.
}
