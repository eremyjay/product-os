//! Wraps an [`InferenceEngine`] with automatic preprocessing pipeline replay.
//!
//! When a model was trained with a preprocessing pipeline (e.g., standard
//! scaling, one-hot encoding), the same transformations must be applied to
//! new inputs at inference time. [`PreprocessedInferenceEngine`] loads a
//! fitted pipeline and applies it to every input before forwarding to the
//! inner engine.
//!
//! # Example
//!
//! ```rust,ignore
//! use product_os_models::inference::*;
//! use product_os_models::preprocessing::Pipeline;
//!
//! // Load the fitted pipeline from JSON
//! let pipeline_json: serde_json::Value = serde_json::from_str(&pipeline_data)?;
//! let pipeline = Pipeline::load(&pipeline_json)?;
//!
//! // Wrap the inference engine with preprocessing
//! let inner = Box::new(ClassicalInferenceEngine::new());
//! let mut engine = PreprocessedInferenceEngine::new(inner, Some(pipeline));
//! engine.load("./data/artifacts/model.json")?;
//!
//! // Input is automatically preprocessed before prediction
//! let output = engine.predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]))?;
//! ```

use crate::core::types::{ModelError, ModelInput, ModelOutput};
use crate::data::dataset::{ColumnData, DataBatch};
use crate::preprocessing::Pipeline;

use super::engine::{InferenceEngine, InferenceMetadata};

/// Inference engine wrapper that applies a fitted preprocessing pipeline
/// to inputs before forwarding them to the inner engine.
pub struct PreprocessedInferenceEngine {
    /// The inner inference engine that performs actual prediction.
    inner: Box<dyn InferenceEngine>,
    /// Optional fitted preprocessing pipeline.
    pipeline: Option<Pipeline>,
}

impl PreprocessedInferenceEngine {
    /// Create a new preprocessed inference engine.
    ///
    /// - `engine`: The inner engine to delegate predictions to.
    /// - `pipeline`: An optional fitted [`Pipeline`] to apply to inputs.
    ///   If `None`, inputs are passed through unchanged.
    pub fn new(engine: Box<dyn InferenceEngine>, pipeline: Option<Pipeline>) -> Self {
        Self {
            inner: engine,
            pipeline,
        }
    }

    /// Set or replace the preprocessing pipeline.
    pub fn set_pipeline(&mut self, pipeline: Pipeline) {
        self.pipeline = Some(pipeline);
    }

    /// Load a preprocessing pipeline from saved JSON.
    pub fn load_pipeline(&mut self, json: &serde_json::Value) -> Result<(), ModelError> {
        let pipeline = Pipeline::load(json)?;
        self.pipeline = Some(pipeline);
        Ok(())
    }

    /// Load a preprocessing pipeline from a JSON file.
    pub fn load_pipeline_from_file(&mut self, path: &str) -> Result<(), ModelError> {
        let data = std::fs::read_to_string(path).map_err(ModelError::Io)?;
        let json: serde_json::Value = serde_json::from_str(&data)?;
        self.load_pipeline(&json)
    }

    /// Convert a `ModelInput::Tabular` to a `DataBatch` for pipeline processing.
    fn tabular_to_batch(features: &[f32]) -> DataBatch {
        // Each feature becomes a column with a single row
        let columns: Vec<ColumnData> = features
            .iter()
            .map(|&v| ColumnData::Float64(vec![Some(v as f64)]))
            .collect();
        DataBatch {
            columns,
            row_count: 1,
        }
    }

    /// Convert a `DataBatch` (single row) back to a `Vec<f32>`.
    fn batch_to_tabular(batch: &DataBatch) -> Vec<f32> {
        batch
            .columns
            .iter()
            .map(|col| col.get_as_f64(0).unwrap_or(0.0) as f32)
            .collect()
    }

    /// Apply the preprocessing pipeline to a `ModelInput`.
    fn preprocess(&self, input: ModelInput) -> Result<ModelInput, ModelError> {
        let pipeline = match &self.pipeline {
            Some(p) => p,
            None => return Ok(input), // No pipeline, pass through
        };

        if !pipeline.is_fitted() {
            return Err(ModelError::InvalidInput(
                "Preprocessing pipeline has not been fitted".into(),
            ));
        }

        match input {
            ModelInput::Tabular(features) => {
                let batch = Self::tabular_to_batch(&features);
                let transformed = pipeline.transform(&batch)?;
                let result = Self::batch_to_tabular(&transformed);
                Ok(ModelInput::Tabular(result))
            }
            ModelInput::TabularBatch(rows) => {
                let mut transformed_rows = Vec::with_capacity(rows.len());
                for row in &rows {
                    let batch = Self::tabular_to_batch(row);
                    let transformed = pipeline.transform(&batch)?;
                    transformed_rows.push(Self::batch_to_tabular(&transformed));
                }
                Ok(ModelInput::TabularBatch(transformed_rows))
            }
            // Non-tabular inputs pass through unchanged
            other => Ok(other),
        }
    }
}

impl InferenceEngine for PreprocessedInferenceEngine {
    fn load(&mut self, artifact_path: &str) -> Result<(), ModelError> {
        self.inner.load(artifact_path)
    }

    fn predict(&self, input: ModelInput) -> Result<ModelOutput, ModelError> {
        let preprocessed = self.preprocess(input)?;
        self.inner.predict(preprocessed)
    }

    fn predict_batch(&self, inputs: Vec<ModelInput>) -> Result<Vec<ModelOutput>, ModelError> {
        let preprocessed: Result<Vec<_>, _> = inputs
            .into_iter()
            .map(|input| self.preprocess(input))
            .collect();
        self.inner.predict_batch(preprocessed?)
    }

    fn predict_stream(
        &self,
        input: ModelInput,
    ) -> Result<std::sync::mpsc::Receiver<Result<ModelOutput, ModelError>>, ModelError> {
        let preprocessed = self.preprocess(input)?;
        self.inner.predict_stream(preprocessed)
    }

    fn unload(&mut self) -> Result<(), ModelError> {
        self.inner.unload()
    }

    fn is_loaded(&self) -> bool {
        self.inner.is_loaded()
    }

    fn metadata(&self) -> Option<&InferenceMetadata> {
        self.inner.metadata()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::types::ModelInput;

    /// A mock engine that returns the input features as regression output (sum).
    struct MockSumEngine {
        loaded: bool,
    }

    impl MockSumEngine {
        fn new() -> Self {
            Self { loaded: false }
        }
    }

    impl InferenceEngine for MockSumEngine {
        fn load(&mut self, _path: &str) -> Result<(), ModelError> {
            self.loaded = true;
            Ok(())
        }

        fn predict(&self, input: ModelInput) -> Result<ModelOutput, ModelError> {
            if !self.loaded {
                return Err(ModelError::InferenceError("Not loaded".into()));
            }
            match input {
                ModelInput::Tabular(v) => {
                    let sum: f32 = v.iter().sum();
                    Ok(ModelOutput::Regression(sum as f64))
                }
                _ => Err(ModelError::InvalidInput("Need Tabular".into())),
            }
        }

        fn unload(&mut self) -> Result<(), ModelError> {
            self.loaded = false;
            Ok(())
        }

        fn is_loaded(&self) -> bool {
            self.loaded
        }

        fn metadata(&self) -> Option<&InferenceMetadata> {
            None
        }
    }

    #[test]
    fn test_preprocessed_engine_passthrough() {
        // Without a pipeline, inputs should pass through unchanged
        let mut engine = PreprocessedInferenceEngine::new(Box::new(MockSumEngine::new()), None);
        engine.load("dummy").unwrap();

        let output = engine
            .predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]))
            .unwrap();
        match output {
            ModelOutput::Regression(v) => assert!((v - 6.0).abs() < 1e-6),
            _ => unreachable!("Expected Regression"),
        }
    }

    #[test]
    fn test_preprocessed_engine_delegates_load_unload() {
        let mut engine = PreprocessedInferenceEngine::new(Box::new(MockSumEngine::new()), None);
        assert!(!engine.is_loaded());

        engine.load("dummy").unwrap();
        assert!(engine.is_loaded());

        engine.unload().unwrap();
        assert!(!engine.is_loaded());
    }

    #[test]
    fn test_preprocessed_engine_batch() {
        let mut engine = PreprocessedInferenceEngine::new(Box::new(MockSumEngine::new()), None);
        engine.load("dummy").unwrap();

        let outputs = engine
            .predict_batch(vec![
                ModelInput::Tabular(vec![1.0, 2.0]),
                ModelInput::Tabular(vec![3.0, 4.0]),
            ])
            .unwrap();
        assert_eq!(outputs.len(), 2);
    }
}
