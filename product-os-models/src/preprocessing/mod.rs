//! Data preprocessing and feature engineering pipelines.
//!
//! This module provides a composable, serializable preprocessing pipeline
//! inspired by scikit-learn's `Pipeline` class, with individual transforms
//! for numeric scaling, categorical encoding, missing-value imputation,
//! feature selection, and text vectorization.
//!
//! # Quick Start
//!
//! ```rust,ignore
//! use product_os_models::preprocessing::{Pipeline, StandardScaler, OneHotEncoder};
//!
//! let mut pipeline = Pipeline::new("my_pipeline");
//! pipeline.add_step("scale", Box::new(StandardScaler::new()));
//! pipeline.add_step("encode", Box::new(OneHotEncoder::new()));
//!
//! pipeline.fit(&train_data, &schema)?;
//! let transformed = pipeline.transform(&test_data)?;
//! ```
//!
//! # Module Layout
//!
//! - **`transform`** -- Core `Transform` trait (fit / transform / serialize)
//! - **`numeric`** -- Numeric scalers and feature generators
//! - **`categorical`** -- Categorical encoders (one-hot, label, ordinal, target)
//! - **`imputation`** -- Missing-value imputers (mean, median, mode, KNN, constant)
//! - **`feature_selection`** -- Feature selectors (variance threshold, select-k-best, correlation)
//! - **`text`** -- Text vectorizers (TF-IDF, count, tokenizer)
//! - **`pipeline`** -- Composable `Pipeline` struct for chaining transforms

pub mod categorical;
pub mod feature_selection;
pub mod imputation;
pub mod numeric;
pub mod pipeline;
pub mod text;
pub mod transform;

// Re-export the Transform trait and pipeline for convenience.
pub use pipeline::Pipeline;
pub use transform::Transform;

// Re-export all numeric transforms.
pub use numeric::{
    LogTransform, MinMaxScaler, Normalizer, PolynomialFeatures, RobustScaler, StandardScaler,
};

// Re-export all categorical transforms.
pub use categorical::{LabelEncoder, OneHotEncoder, OrdinalEncoder, TargetEncoder};

// Re-export all imputers.
pub use imputation::{ConstantImputer, KnnImputer, MeanImputer, MedianImputer, ModeImputer};

// Re-export all feature selectors.
pub use feature_selection::{CorrelationFilter, SelectKBest, VarianceThreshold};

// Re-export text transforms.
pub use text::{CountVectorizer, TextTokenizer, TfidfVectorizer};
