//! Unified trait hierarchy for all model kinds in the ML platform.
//!
//! The base [`ModelKind`] trait is implemented by every model. Extension
//! traits add capabilities such as training ([`Trainable`]), LLM generation
//! ([`LlmCapable`]), educational content ([`Educatable`]), and pre-trained
//! weight loading ([`PretrainedLoadable`]).

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::types::{ModelError, ModelInput, ModelOutput};

// ---------------------------------------------------------------------------
// Enums & value types
// ---------------------------------------------------------------------------

/// Broad category that a model belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ModelCategory {
    /// Classical ML algorithms (e.g., backed by the classical adapter).
    Classical,
    /// Deep learning models (e.g., Burn-backed).
    DeepLearning,
    /// Large Language Models (existing candle-backed inference).
    LLM,
    /// Custom computational-graph models.
    Custom,
    /// Reinforcement learning agents (DQN, PPO, etc.).
    ReinforcementLearning,
}

/// Capability flags describing what a model kind supports.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelCapabilities {
    /// Whether the model can be trained on new data.
    pub trainable: bool,
    /// Whether the model supports streaming output.
    pub streamable: bool,
    /// Whether training / inference can be GPU-accelerated.
    pub gpu_accelerated: bool,
    /// Whether the model can be exported to ONNX.
    pub exportable_onnx: bool,
    /// Whether the model has educational content.
    pub has_education: bool,
    /// Whether pre-trained weights are available.
    pub pretrained_available: bool,
}

/// Supported model artifact (weights) formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArtifactFormat {
    /// Rust bincode serialisation.
    Bincode,
    /// Hugging Face SafeTensors.
    SafeTensors,
    /// Apple CoreML model/package artifact.
    CoreML,
    /// TensorFlow Lite flatbuffer model.
    TFLite,
    /// ONNX interchange format.
    ONNX,
    /// GGUF quantised format.
    GGUF,
    /// Plain JSON.
    Json,
}

// ---------------------------------------------------------------------------
// Hyperparameter schema (for UI generation)
// ---------------------------------------------------------------------------

/// Schema describing the hyperparameters a model kind accepts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HyperparameterSchema {
    /// Ordered list of parameter definitions.
    pub parameters: Vec<HyperparameterDef>,
}

/// A single hyperparameter definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HyperparameterDef {
    /// Machine-readable name (e.g., `"learning_rate"`).
    pub name: String,
    /// Human-readable description.
    pub description: String,
    /// Value type.
    pub param_type: ParamType,
    /// Default value (JSON).
    pub default: serde_json::Value,
    /// Optional range / step constraints.
    pub constraints: Option<ParamConstraints>,
}

/// The value type of a hyperparameter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ParamType {
    /// Floating-point number.
    Float,
    /// Integer.
    Int,
    /// Boolean toggle.
    Bool,
    /// Categorical choice from a fixed set.
    Categorical(Vec<String>),
}

/// Numeric constraints for a hyperparameter.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamConstraints {
    /// Minimum allowed value.
    pub min: Option<f64>,
    /// Maximum allowed value.
    pub max: Option<f64>,
    /// Recommended step size.
    pub step: Option<f64>,
}

// ---------------------------------------------------------------------------
// Training / evaluation config & result types
// ---------------------------------------------------------------------------

/// Requirements that a dataset must satisfy for training.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DataRequirements {
    /// Minimum number of samples.
    pub min_samples: usize,
    /// Accepted input column types (e.g., `"numeric"`, `"categorical"`).
    pub input_types: Vec<String>,
    /// Expected target column type (`None` for unsupervised).
    pub target_type: Option<String>,
    /// Whether the model can handle missing values natively.
    pub supports_missing: bool,
}

/// Preprocessing strategy for feature scaling.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub enum Preprocessing {
    /// No preprocessing.
    #[default]
    None,
    /// Z-score standardisation (mean=0, std=1).
    Standardize,
    /// Min-max normalisation to \[0, 1\].
    Normalize,
}

/// Strategy for handling class imbalance.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub enum ClassWeightStrategy {
    /// No class weighting.
    #[default]
    None,
    /// Automatically compute inverse-frequency weights.
    Balanced,
}

/// How to handle missing values before training.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub enum MissingValueStrategy {
    /// Drop rows with any missing value.
    #[default]
    DropRows,
    /// Replace missing values with the column mean (numeric) or mode (categorical).
    MeanImputation,
    /// Replace missing values with the column median (numeric) or mode (categorical).
    MedianImputation,
}

/// Evaluation strategy (holdout vs. cross-validation).
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub enum EvaluationStrategy {
    /// Single train/test holdout split.
    #[default]
    Holdout,
    /// K-fold cross-validation.
    KFold {
        /// Number of folds (>= 2).
        k: usize,
    },
}

/// Split strategy sent from the API layer.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub enum SplitStrategyConfig {
    /// Random shuffle split (default).
    #[default]
    Random,
    /// Stratified split preserving class proportions (for classification datasets).
    Stratified,
    /// Time-series split (first rows train, last rows test).
    TimeSeries,
}

/// Configuration for a training run.
///
/// # Examples
///
/// ```rust
/// use product_os_models::core::traits::TrainConfig;
///
/// let config = TrainConfig {
///     hyperparameters: serde_json::json!({
///         "learning_rate": 0.01,
///         "max_depth": 5
///     }),
///     dataset_id: "iris-001".to_string(),
///     validation_split: 0.2,
///     max_epochs: Some(100),
///     early_stopping_patience: Some(10),
///     ..Default::default()
/// };
///
/// assert_eq!(config.validation_split, 0.2);
/// ```
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrainConfig {
    /// Hyperparameter values (JSON object).
    pub hyperparameters: serde_json::Value,
    /// ID of the dataset to train on.
    pub dataset_id: String,
    /// Fraction of data held out for validation.
    pub validation_split: f64,
    /// Maximum number of epochs (deep learning).
    pub max_epochs: Option<usize>,
    /// Patience for early stopping.
    pub early_stopping_patience: Option<usize>,
    // -- New training performance fields --
    /// Split strategy (Random, Stratified, TimeSeries).
    #[serde(default)]
    pub split_strategy: SplitStrategyConfig,
    /// Whether to shuffle data before splitting (default true).
    #[serde(default = "default_true")]
    pub shuffle: bool,
    /// Random seed for reproducible splits.
    #[serde(default = "default_seed")]
    pub random_seed: u64,
    /// Feature preprocessing (standardise / normalise / none).
    #[serde(default)]
    pub preprocessing: Preprocessing,
    /// Class weighting strategy for classification models.
    #[serde(default)]
    pub class_weight: ClassWeightStrategy,
    /// Missing value handling strategy.
    #[serde(default)]
    pub missing_value_strategy: MissingValueStrategy,
    /// Evaluation strategy (holdout or k-fold cross-validation).
    #[serde(default)]
    pub evaluation_strategy: EvaluationStrategy,
    /// Explicit target column name (default: last column).
    pub target_column: Option<String>,
    /// Explicit feature column names (default: all except target).
    pub feature_columns: Option<Vec<String>>,
}

fn default_true() -> bool {
    true
}

fn default_seed() -> u64 {
    42
}

impl Default for TrainConfig {
    fn default() -> Self {
        Self {
            hyperparameters: serde_json::Value::Object(Default::default()),
            dataset_id: String::new(),
            validation_split: 0.2,
            max_epochs: None,
            early_stopping_patience: None,
            split_strategy: SplitStrategyConfig::default(),
            shuffle: true,
            random_seed: 42,
            preprocessing: Preprocessing::default(),
            class_weight: ClassWeightStrategy::default(),
            missing_value_strategy: MissingValueStrategy::default(),
            evaluation_strategy: EvaluationStrategy::default(),
            target_column: None,
            feature_columns: None,
        }
    }
}

/// Result returned after a training run completes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrainResult {
    /// Path to the saved model artifact.
    pub artifact_path: String,
    /// Final metric values.
    pub final_metrics: HashMap<String, f64>,
    /// Total epochs completed.
    pub epochs_completed: usize,
    /// Wall-clock training time in seconds.
    pub training_time_secs: f64,
}

/// Configuration for an evaluation pass.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalConfig {
    /// ID of the evaluation dataset.
    pub dataset_id: String,
    /// Path to the model artifact.
    pub artifact_path: String,
    /// Names of metrics to compute.
    pub metrics: Vec<String>,
}

/// Result of an evaluation pass.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalResult {
    /// Metric name -> value.
    pub metrics: HashMap<String, f64>,
    /// Confusion matrix (classification only).
    pub confusion_matrix: Option<Vec<Vec<usize>>>,
    /// Per-class metrics (classification only).
    pub per_class_metrics: Option<HashMap<String, HashMap<String, f64>>>,
}

// ---------------------------------------------------------------------------
// Education content types
// ---------------------------------------------------------------------------

/// Structured educational content for a model kind.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EducationContent {
    /// Title of the model kind.
    pub title: String,
    /// One-line summary.
    pub summary: String,
    /// In-depth theory (Markdown with KaTeX maths).
    pub theory: String,
    /// Step-by-step walkthrough of how the algorithm works.
    pub how_it_works: Vec<EducationStep>,
    /// When to use this model kind.
    pub use_cases: Vec<String>,
    /// Known limitations.
    pub limitations: Vec<String>,
    /// Key mathematical formulas.
    pub key_formulas: Vec<Formula>,
    /// Further reading references.
    pub references: Vec<Reference>,
    /// Training tips specific to this model (e.g. recommended preprocessing, common pitfalls).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub training_tips: Vec<String>,
}

/// A single step in an educational walkthrough.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EducationStep {
    /// Step title.
    pub title: String,
    /// Step description.
    pub description: String,
    /// Optional hint for the frontend on what visualisation to show.
    pub visualization_hint: Option<String>,
}

/// A mathematical formula used in educational content.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Formula {
    /// Human-readable name.
    pub name: String,
    /// LaTeX representation.
    pub latex: String,
    /// Plain-English description.
    pub description: String,
}

/// A literature / web reference.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Reference {
    /// Title of the reference.
    pub title: String,
    /// Optional URL.
    pub url: Option<String>,
    /// Optional author list.
    pub authors: Option<String>,
}

// ---------------------------------------------------------------------------
// LLM generation params (used by LlmCapable)
// ---------------------------------------------------------------------------

/// Parameters for LLM text generation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GenerationParams {
    /// Sampling temperature (0.0 = greedy).
    pub temperature: f64,
    /// Top-p (nucleus) sampling.
    pub top_p: Option<f64>,
    /// Top-k sampling.
    pub top_k: Option<usize>,
    /// Maximum number of tokens to generate.
    pub max_tokens: Option<usize>,
    /// Repeat penalty.
    pub repeat_penalty: Option<f32>,
}

impl Default for GenerationParams {
    fn default() -> Self {
        Self {
            temperature: 0.8,
            top_p: None,
            top_k: None,
            max_tokens: Some(1024),
            repeat_penalty: Some(1.1),
        }
    }
}

// ---------------------------------------------------------------------------
// Core traits
// ---------------------------------------------------------------------------

/// Base trait for **all** model kinds in the platform.
///
/// Every classical ML model, deep learning architecture, LLM, and custom
/// graph model implements this trait.
///
/// # Async & Thread Safety
///
/// Async methods return `Pin<Box<dyn Future<..> + Send + '_>>` so they
/// can be `.await`ed across thread boundaries in any async runtime.
///
/// # Examples
///
/// ```rust
/// use product_os_models::core::traits::{ModelKind, ModelCategory, ModelCapabilities};
///
/// // Query a model kind's metadata
/// fn describe_model(kind: &dyn ModelKind) {
///     println!("ID: {}", kind.id());
///     println!("Name: {}", kind.name());
///     println!("Category: {:?}", kind.category());
///     let caps = kind.capabilities();
///     println!("Trainable: {}", caps.trainable);
///     println!("Has education: {}", caps.has_education);
/// }
/// ```
pub trait ModelKind: Send + Sync {
    /// Unique machine-readable identifier (e.g., `"classical-linear-regression"`).
    fn id(&self) -> &str;

    /// Human-readable display name.
    fn name(&self) -> &str;

    /// Broad category of the model.
    fn category(&self) -> ModelCategory;

    /// Capability flags.
    fn capabilities(&self) -> ModelCapabilities;

    /// Run inference / prediction on the given input.
    fn predict(
        &self,
        input: ModelInput,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<ModelOutput, ModelError>> + Send + '_>,
    >;
}

/// Extension trait for models that can be **trained** on data.
///
/// # Examples
///
/// ```rust,ignore
/// use product_os_models::{Trainable, TrainConfig, MetricLogger};
///
/// async fn train_model(model: &dyn Trainable, logger: &dyn MetricLogger) {
///     let config = TrainConfig {
///         hyperparameters: serde_json::json!({"learning_rate": 0.01}),
///         dataset_id: "iris-001".to_string(),
///         validation_split: 0.2,
///         max_epochs: Some(100),
///         early_stopping_patience: Some(10),
///         ..Default::default()
///     };
///
///     let result = model.train(config, logger).await.unwrap();
///     println!("Training complete in {:.1}s", result.training_time_secs);
///     println!("Final metrics: {:?}", result.final_metrics);
/// }
/// ```
pub trait Trainable: ModelKind {
    /// Returns the hyperparameter schema for UI generation.
    fn hyperparameter_schema(&self) -> HyperparameterSchema;

    /// Describes the data requirements for training.
    fn data_requirements(&self) -> DataRequirements;

    /// Train the model, logging progress via the given [`MetricLogger`].
    fn train(
        &self,
        config: TrainConfig,
        logger: &dyn MetricLogger,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<TrainResult, ModelError>> + Send + '_>,
    >;

    /// Evaluate a trained artifact on a dataset.
    fn evaluate(
        &self,
        config: EvalConfig,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<EvalResult, ModelError>> + Send + '_>,
    >;
}

/// Extension trait for **LLM-specific** capabilities.
///
/// Wraps the existing `Model` trait functionality from the `llm` module
/// behind a unified interface.
///
/// # Note on `GenerationParams`
///
/// The current [`LlmModelAdapter`](crate::llm::adapter::LlmModelAdapter)
/// implementation uses the parameters baked into `Parameters` at model
/// creation time. Per-call `GenerationParams` are accepted for API
/// compatibility and will be wired through in a future release.
#[cfg(feature = "llm-core")]
pub trait LlmCapable: ModelKind {
    /// Format a raw prompt for this model's expected template.
    fn format_input(&self, prompt: &str) -> String;

    /// Return the end-of-string token.
    fn end_of_string_token(&self) -> String;

    /// Whether this model uses key-value caching.
    fn use_kv_cache(&self) -> bool;

    /// Generate text (non-streaming).
    fn generate(
        &self,
        prompt: &str,
        params: &GenerationParams,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<ModelOutput, ModelError>> + Send + '_>,
    >;

    /// Generate text (streaming).
    fn generate_stream(
        &self,
        prompt: &str,
        params: &GenerationParams,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<ModelOutput, ModelError>> + Send + '_>,
    >;
}

/// Extension trait for models that provide **educational content**.
///
/// # Examples
///
/// ```rust,ignore
/// use product_os_models::Educatable;
///
/// fn show_education(model: &dyn Educatable) {
///     let edu = model.education_content();
///     println!("## {}", edu.title);
///     println!("{}", edu.summary);
///     println!("\n### Theory\n{}", edu.theory);
///     for step in &edu.how_it_works {
///         println!("- **{}**: {}", step.title, step.description);
///     }
/// }
/// ```
pub trait Educatable: ModelKind {
    /// Return the education material for this model kind.
    fn education_content(&self) -> EducationContent;
}

/// Extension trait for models that can **load pre-trained weights**.
pub trait PretrainedLoadable: ModelKind {
    /// Load pre-trained weights from the given path.
    fn load_pretrained(
        &self,
        path: &Path,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), ModelError>> + Send + '_>>;

    /// Artifact formats this model can load.
    fn supported_formats(&self) -> Vec<ArtifactFormat>;
}

/// Callback trait for logging training metrics in real time.
///
/// Implementations may write to experiment stores, SSE channels, or the console.
pub trait MetricLogger: Send + Sync {
    /// Log a single metric at a given step.
    fn log_metric(&self, name: &str, value: f64, step: usize);

    /// Log all metrics for a completed epoch.
    fn log_epoch(&self, epoch: usize, metrics: &HashMap<String, f64>);

    /// Log a free-form message.
    fn log_message(&self, message: &str);
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_model_category_serialization() {
        let cats = vec![
            ModelCategory::Classical,
            ModelCategory::DeepLearning,
            ModelCategory::LLM,
            ModelCategory::Custom,
            ModelCategory::ReinforcementLearning,
        ];
        for cat in cats {
            let json = serde_json::to_string(&cat).unwrap();
            let de: ModelCategory = serde_json::from_str(&json).unwrap();
            assert_eq!(cat, de);
        }
    }

    #[test]
    fn test_model_capabilities_default() {
        let caps = ModelCapabilities::default();
        assert!(!caps.trainable);
        assert!(!caps.streamable);
        assert!(!caps.gpu_accelerated);
        assert!(!caps.exportable_onnx);
        assert!(!caps.has_education);
        assert!(!caps.pretrained_available);
    }

    #[test]
    fn test_artifact_format_serialization() {
        let fmts = vec![
            ArtifactFormat::Bincode,
            ArtifactFormat::SafeTensors,
            ArtifactFormat::ONNX,
            ArtifactFormat::GGUF,
            ArtifactFormat::Json,
        ];
        for fmt in fmts {
            let json = serde_json::to_string(&fmt).unwrap();
            let de: ArtifactFormat = serde_json::from_str(&json).unwrap();
            assert_eq!(fmt, de);
        }
    }

    #[test]
    fn test_hyperparameter_schema() {
        let schema = HyperparameterSchema {
            parameters: vec![HyperparameterDef {
                name: "learning_rate".into(),
                description: "Step size for gradient descent".into(),
                param_type: ParamType::Float,
                default: serde_json::json!(0.01),
                constraints: Some(ParamConstraints {
                    min: Some(0.0001),
                    max: Some(1.0),
                    step: Some(0.001),
                }),
            }],
        };
        assert_eq!(schema.parameters.len(), 1);
        assert_eq!(schema.parameters[0].name, "learning_rate");
    }

    #[test]
    fn test_generation_params_default() {
        let p = GenerationParams::default();
        assert_eq!(p.temperature, 0.8);
        assert_eq!(p.max_tokens, Some(1024));
        assert_eq!(p.repeat_penalty, Some(1.1));
    }

    #[test]
    fn test_train_config_serialization() {
        let cfg = TrainConfig {
            hyperparameters: serde_json::json!({"lr": 0.01}),
            dataset_id: "iris-001".into(),
            validation_split: 0.2,
            max_epochs: Some(100),
            early_stopping_patience: Some(10),
            ..Default::default()
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let de: TrainConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.dataset_id, "iris-001");
        assert_eq!(de.validation_split, 0.2);
        assert!(de.shuffle);
        assert_eq!(de.random_seed, 42);
        assert_eq!(de.preprocessing, Preprocessing::None);
    }

    #[test]
    fn test_education_content() {
        let edu = EducationContent {
            title: "Linear Regression".into(),
            summary: "Predicts continuous values".into(),
            theory: "## Theory\n$$y = wx + b$$".into(),
            how_it_works: vec![EducationStep {
                title: "Fit".into(),
                description: "Minimise MSE".into(),
                visualization_hint: Some("line_chart".into()),
            }],
            use_cases: vec!["House prices".into()],
            limitations: vec!["Assumes linearity".into()],
            key_formulas: vec![Formula {
                name: "MSE".into(),
                latex: r"\frac{1}{n}\sum(y_i - \hat{y}_i)^2".into(),
                description: "Mean squared error".into(),
            }],
            references: vec![Reference {
                title: "ISLR".into(),
                url: Some("https://www.statlearning.com/".into()),
                authors: Some("James et al.".into()),
            }],
            training_tips: vec!["Scale features before fitting".into()],
        };
        assert_eq!(edu.title, "Linear Regression");
        assert_eq!(edu.how_it_works.len(), 1);
        assert_eq!(edu.key_formulas.len(), 1);
    }
}
