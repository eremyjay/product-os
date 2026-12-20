//! Composable, serializable preprocessing pipeline.
//!
//! A `Pipeline` chains multiple [`Transform`] steps in sequence. When
//! `fit()` is called, each step is fitted and then used to transform
//! the data before passing it to the next step. The entire pipeline
//! can be serialized to JSON and restored for inference replay.
//!
//! # Example
//!
//! ```rust,ignore
//! use product_os_models::preprocessing::*;
//!
//! let mut pipeline = Pipeline::new("my_pipeline");
//! pipeline
//!     .add_step("impute", Box::new(MeanImputer::new()))
//!     .add_step("scale", Box::new(StandardScaler::new()));
//!
//! pipeline.fit(&train_data, &schema)?;
//! let transformed = pipeline.transform(&test_data)?;
//!
//! // Serialize for later use.
//! let json = pipeline.save()?;
//! let loaded = Pipeline::load(&json)?;
//! ```

use super::transform::Transform;
use crate::core::ModelError;
use crate::data::{DataBatch, DatasetSchema};

/// A named step in a preprocessing pipeline.
/// Holds a name, transform type identifier, and the transform instance.
pub struct PipelineStep {
    /// Human-readable name for this step.
    pub name: String,
    /// The transform type identifier (used for serialization).
    pub transform_type: String,
    /// The concrete transform instance.
    pub transform: Box<dyn Transform>,
}

/// A composable, serializable preprocessing pipeline.
///
/// Steps are executed in order: each step's output becomes the next step's input.
///
/// # Examples
///
/// ```rust,ignore
/// use product_os_models::preprocessing::*;
///
/// let mut pipeline = Pipeline::new("my_pipeline");
/// pipeline
///     .add_step("impute", Box::new(MeanImputer::new()))
///     .add_step("scale", Box::new(StandardScaler::new()));
///
/// pipeline.fit(&train_data, &schema)?;
/// let transformed = pipeline.transform(&test_data)?;
/// ```
pub struct Pipeline {
    /// Human-readable pipeline name.
    pub name: String,
    /// Ordered list of transform steps.
    steps: Vec<PipelineStep>,
    /// Whether all steps have been fitted.
    is_fitted: bool,
}

impl Pipeline {
    /// Create a new empty pipeline with the given name.
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            steps: Vec::new(),
            is_fitted: false,
        }
    }

    /// Add a named transform step to the pipeline.
    ///
    /// Steps are executed in the order they are added.
    pub fn add_step(&mut self, name: &str, transform: Box<dyn Transform>) -> &mut Self {
        let transform_type = transform.name().to_string();
        self.steps.push(PipelineStep {
            name: name.to_string(),
            transform_type,
            transform,
        });
        self
    }

    /// Returns the number of steps in the pipeline.
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    /// Returns `true` if the pipeline has no steps.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Returns `true` if all steps have been fitted.
    pub fn is_fitted(&self) -> bool {
        self.is_fitted
    }

    /// Returns the names of all steps in the order they are executed.
    pub fn step_names(&self) -> Vec<&str> {
        self.steps.iter().map(|s| s.name.as_str()).collect()
    }

    /// Fit all steps sequentially on training data.
    ///
    /// Each step is fitted on the current data, then the data is transformed
    /// and passed to the next step.
    pub fn fit(&mut self, data: &DataBatch, schema: &DatasetSchema) -> Result<(), ModelError> {
        let mut current = DataBatch {
            columns: data.columns.clone(),
            row_count: data.row_count,
        };

        for step in &mut self.steps {
            step.transform.fit(&current, schema)?;
            current = step.transform.transform(&current)?;
        }

        self.is_fitted = true;
        Ok(())
    }

    /// Transform data through all fitted steps.
    ///
    /// Must be called after [`fit`](Pipeline::fit).
    pub fn transform(&self, data: &DataBatch) -> Result<DataBatch, ModelError> {
        if !self.is_fitted {
            return Err(ModelError::InvalidInput(
                "Pipeline has not been fitted. Call fit() first.".into(),
            ));
        }

        let mut current = DataBatch {
            columns: data.columns.clone(),
            row_count: data.row_count,
        };

        for step in &self.steps {
            current = step.transform.transform(&current)?;
        }

        Ok(current)
    }

    /// Convenience: fit then transform in one call.
    pub fn fit_transform(
        &mut self,
        data: &DataBatch,
        schema: &DatasetSchema,
    ) -> Result<DataBatch, ModelError> {
        self.fit(data, schema)?;
        self.transform(data)
    }

    /// Serialize the entire pipeline (including fitted parameters) to JSON.
    ///
    /// The JSON includes step names, transform types, and fitted parameters
    /// so the pipeline can be fully restored via [`load`](Pipeline::load).
    pub fn save(&self) -> Result<serde_json::Value, ModelError> {
        let steps: Vec<serde_json::Value> = self
            .steps
            .iter()
            .map(|step| {
                let params = step.transform.to_json()?;
                Ok(serde_json::json!({
                    "name": step.name,
                    "transform_type": step.transform_type,
                    "params": params,
                }))
            })
            .collect::<Result<_, ModelError>>()?;

        Ok(serde_json::json!({
            "name": self.name,
            "steps": steps,
            "is_fitted": self.is_fitted,
        }))
    }

    /// Deserialize a pipeline from JSON (the inverse of [`save`](Pipeline::save)).
    ///
    /// Each step's transform is reconstructed from its `transform_type` and
    /// serialized parameters.
    pub fn load(json: &serde_json::Value) -> Result<Self, ModelError> {
        let name = json
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("pipeline")
            .to_string();
        let is_fitted = json
            .get("is_fitted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let steps_json = json
            .get("steps")
            .and_then(|v| v.as_array())
            .ok_or_else(|| ModelError::Serialization("missing 'steps' array".into()))?;

        let mut steps = Vec::with_capacity(steps_json.len());
        for step_json in steps_json {
            let step_name = step_json
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let transform_type = step_json
                .get("transform_type")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let params = step_json
                .get("params")
                .ok_or_else(|| ModelError::Serialization("missing 'params'".into()))?;

            let transform = deserialize_transform(&transform_type, params)?;
            steps.push(PipelineStep {
                name: step_name,
                transform_type,
                transform,
            });
        }

        Ok(Pipeline {
            name,
            steps,
            is_fitted,
        })
    }
}

/// Deserialize a transform from its type name and JSON parameters.
///
/// This is the central dispatch function for all supported transform types.
fn deserialize_transform(
    transform_type: &str,
    params: &serde_json::Value,
) -> Result<Box<dyn Transform>, ModelError> {
    use crate::preprocessing::*;

    match transform_type {
        // Numeric transforms
        "StandardScaler" => numeric::StandardScaler::from_json(params),
        "MinMaxScaler" => numeric::MinMaxScaler::from_json(params),
        "RobustScaler" => numeric::RobustScaler::from_json(params),
        "Normalizer" => numeric::Normalizer::from_json(params),
        "PolynomialFeatures" => numeric::PolynomialFeatures::from_json(params),
        "LogTransform" => numeric::LogTransform::from_json(params),

        // Categorical transforms
        "OneHotEncoder" => categorical::OneHotEncoder::from_json(params),
        "LabelEncoder" => categorical::LabelEncoder::from_json(params),
        "OrdinalEncoder" => categorical::OrdinalEncoder::from_json(params),
        "TargetEncoder" => categorical::TargetEncoder::from_json(params),

        // Imputation
        "MeanImputer" => imputation::MeanImputer::from_json(params),
        "MedianImputer" => imputation::MedianImputer::from_json(params),
        "ModeImputer" => imputation::ModeImputer::from_json(params),
        "KnnImputer" => imputation::KnnImputer::from_json(params),
        "ConstantImputer" => imputation::ConstantImputer::from_json(params),

        // Feature selection
        "VarianceThreshold" => feature_selection::VarianceThreshold::from_json(params),
        "SelectKBest" => feature_selection::SelectKBest::from_json(params),
        "CorrelationFilter" => feature_selection::CorrelationFilter::from_json(params),

        // Text transforms
        "TfidfVectorizer" => text::TfidfVectorizer::from_json(params),
        "CountVectorizer" => text::CountVectorizer::from_json(params),
        "TextTokenizer" => text::TextTokenizer::from_json(params),

        _ => Err(ModelError::Serialization(format!(
            "Unknown transform type: '{}'",
            transform_type
        ))),
    }
}

/// List all available transform type names (for API discovery).
pub fn available_transforms() -> Vec<&'static str> {
    vec![
        "StandardScaler",
        "MinMaxScaler",
        "RobustScaler",
        "Normalizer",
        "PolynomialFeatures",
        "LogTransform",
        "OneHotEncoder",
        "LabelEncoder",
        "OrdinalEncoder",
        "TargetEncoder",
        "MeanImputer",
        "MedianImputer",
        "ModeImputer",
        "KnnImputer",
        "ConstantImputer",
        "VarianceThreshold",
        "SelectKBest",
        "CorrelationFilter",
        "TfidfVectorizer",
        "CountVectorizer",
        "TextTokenizer",
    ]
}
