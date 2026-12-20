//! Inference engine for classical ML models backed by the classical adapter.
//!
//! Loads JSON-serialized [`TrainedArtifact`] files produced by the `classical`
//! module and uses the existing `predict_with_artifact` dispatch function
//! for prediction.
//!
//! # Supported Formats
//!
//! - **JSON** artifacts written by `ClassicalModelKind::save_artifact`.
//!
//! # Example
//!
//! ```rust,ignore
//! use product_os_models::inference::ClassicalInferenceEngine;
//! use product_os_models::inference::InferenceEngine;
//! use product_os_models::core::types::ModelInput;
//!
//! let mut engine = ClassicalInferenceEngine::new();
//! engine.load("./data/artifacts/classical-linear-regression/model.json")?;
//!
//! let output = engine.predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]))?;
//! println!("{:?}", output);
//! ```

use crate::classical::adapter::{
    predict_with_artifact, ArtifactBundle, ScalerParams, TrainedArtifact,
};
use crate::core::traits::ArtifactFormat;
use crate::core::types::{ModelError, ModelInput, ModelOutput};

use super::engine::{InferenceEngine, InferenceMetadata};

/// Inference engine for classical ML models.
///
/// Loads a JSON-serialized [`ArtifactBundle`] (or bare [`TrainedArtifact`])
/// and dispatches predictions to the appropriate algorithm implementation.
pub struct ClassicalInferenceEngine {
    /// The loaded trained artifact, if any.
    artifact: Option<TrainedArtifact>,
    /// Feature scaler saved alongside the artifact.
    scaler: Option<ScalerParams>,
    /// Metadata about the loaded model.
    metadata: Option<InferenceMetadata>,
}

impl ClassicalInferenceEngine {
    /// Create a new engine with no model loaded.
    pub fn new() -> Self {
        Self {
            artifact: None,
            scaler: None,
            metadata: None,
        }
    }

    /// Infer the model kind ID from a [`TrainedArtifact`] variant.
    fn artifact_kind_id(artifact: &TrainedArtifact) -> &'static str {
        match artifact {
            TrainedArtifact::LinearRegression { .. } => "classical-linear-regression",
            TrainedArtifact::LogisticRegression { .. } => "classical-logistic-regression",
            TrainedArtifact::DecisionTreeClassifier { .. } => "classical-decision-tree-classifier",
            TrainedArtifact::DecisionTreeRegressor { .. } => "classical-decision-tree-regressor",
            TrainedArtifact::RandomForestClassifier { .. } => "classical-random-forest-classifier",
            TrainedArtifact::RandomForestRegressor { .. } => "classical-random-forest-regressor",
            TrainedArtifact::SvmClassifier { .. } => "classical-svm-classifier",
            TrainedArtifact::SvmRegressor { .. } => "classical-svm-regressor",
            TrainedArtifact::KMeans { .. } => "classical-kmeans",
            TrainedArtifact::Dbscan { .. } => "classical-dbscan",
            TrainedArtifact::GaussianNaiveBayes { .. } => "classical-naive-bayes",
            TrainedArtifact::ElasticNet { .. } => "classical-elasticnet",
            TrainedArtifact::Knn { .. } => "classical-knn",
            TrainedArtifact::Pca { .. } => "classical-pca",
            TrainedArtifact::GaussianMixture { .. } => "classical-gaussian-mixture",
            TrainedArtifact::GradientBoostingClassifier { .. } => {
                "classical-gradient-boosting-classifier"
            }
            TrainedArtifact::GradientBoostingRegressor { .. } => {
                "classical-gradient-boosting-regressor"
            }
            TrainedArtifact::AdaBoostClassifier { .. } => "classical-adaboost-classifier",
            TrainedArtifact::AdaBoostRegressor { .. } => "classical-adaboost-regressor",
            TrainedArtifact::IsolationForest { .. } => "classical-isolation-forest",
            TrainedArtifact::SpectralClustering { .. } => "classical-spectral-clustering",
            TrainedArtifact::Tsne { .. } => "classical-tsne",
            TrainedArtifact::Umap { .. } => "classical-umap",
            TrainedArtifact::Arima { .. } => "classical-arima",
            TrainedArtifact::BayesianLinearRegression { .. } => {
                "classical-bayesian-linear-regression"
            }
            TrainedArtifact::BayesianLogisticRegression { .. } => {
                "classical-bayesian-logistic-regression"
            }
        }
    }

    /// Infer the output type from a [`TrainedArtifact`] variant.
    fn artifact_output_type(artifact: &TrainedArtifact) -> &'static str {
        match artifact {
            TrainedArtifact::LinearRegression { .. }
            | TrainedArtifact::DecisionTreeRegressor { .. }
            | TrainedArtifact::RandomForestRegressor { .. }
            | TrainedArtifact::SvmRegressor { .. }
            | TrainedArtifact::ElasticNet { .. } => "regression",
            TrainedArtifact::LogisticRegression { .. }
            | TrainedArtifact::DecisionTreeClassifier { .. }
            | TrainedArtifact::RandomForestClassifier { .. }
            | TrainedArtifact::SvmClassifier { .. }
            | TrainedArtifact::GaussianNaiveBayes { .. } => "classification",
            TrainedArtifact::KMeans { .. }
            | TrainedArtifact::Dbscan { .. }
            | TrainedArtifact::GaussianMixture { .. }
            | TrainedArtifact::SpectralClustering { .. } => "clustering",
            TrainedArtifact::Knn { .. } => "classification_or_regression",
            TrainedArtifact::Pca { .. }
            | TrainedArtifact::Tsne { .. }
            | TrainedArtifact::Umap { .. } => "dimensionality_reduction",
            TrainedArtifact::GradientBoostingRegressor { .. }
            | TrainedArtifact::AdaBoostRegressor { .. }
            | TrainedArtifact::BayesianLinearRegression { .. } => "regression",
            TrainedArtifact::GradientBoostingClassifier { .. }
            | TrainedArtifact::AdaBoostClassifier { .. }
            | TrainedArtifact::BayesianLogisticRegression { .. } => "classification",
            TrainedArtifact::IsolationForest { .. } => "anomaly_detection",
            TrainedArtifact::Arima { .. } => "forecasting",
        }
    }
}

impl Default for ClassicalInferenceEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl InferenceEngine for ClassicalInferenceEngine {
    fn load(&mut self, artifact_path: &str) -> Result<(), ModelError> {
        let data = std::fs::read_to_string(artifact_path).map_err(ModelError::Io)?;

        let (artifact, scaler, feature_names) =
            if let Ok(bundle) = serde_json::from_str::<ArtifactBundle>(&data) {
                let names = bundle.feature_names.clone();
                (bundle.artifact, bundle.scaler, names)
            } else {
                (
                    serde_json::from_str::<TrainedArtifact>(&data)?,
                    None,
                    Vec::new(),
                )
            };

        let kind_id = Self::artifact_kind_id(&artifact).to_string();
        let output_type = Self::artifact_output_type(&artifact).to_string();

        let input_schema = if !feature_names.is_empty() {
            feature_names
        } else {
            match artifact.feature_count() {
                Some(n) => (0..n).map(|i| format!("feature_{}", i + 1)).collect(),
                None => Vec::new(),
            }
        };

        self.metadata = Some(InferenceMetadata {
            model_kind_id: kind_id,
            input_schema,
            output_type,
            artifact_format: ArtifactFormat::Json,
            preprocessing_pipeline_id: None,
        });
        self.scaler = scaler;
        self.artifact = Some(artifact);

        Ok(())
    }

    fn predict(&self, input: ModelInput) -> Result<ModelOutput, ModelError> {
        let artifact = self.artifact.as_ref().ok_or_else(|| {
            ModelError::InferenceError("No model loaded. Call load() first.".into())
        })?;

        let features = match &input {
            ModelInput::Tabular(v) => v.iter().map(|x| *x as f64).collect::<Vec<f64>>(),
            ModelInput::TabularBatch(rows) => {
                if rows.is_empty() {
                    return Err(ModelError::InvalidInput("Empty batch".into()));
                }
                rows[0].iter().map(|x| *x as f64).collect()
            }
            _ => {
                return Err(ModelError::InvalidInput(
                    "Classical models require Tabular or TabularBatch input".into(),
                ))
            }
        };

        predict_with_artifact(artifact, &features, &input)
    }

    fn predict_batch(&self, inputs: Vec<ModelInput>) -> Result<Vec<ModelOutput>, ModelError> {
        let artifact = self.artifact.as_ref().ok_or_else(|| {
            ModelError::InferenceError("No model loaded. Call load() first.".into())
        })?;

        let mut outputs = Vec::with_capacity(inputs.len());
        for input in &inputs {
            let features = match input {
                ModelInput::Tabular(v) => v.iter().map(|x| *x as f64).collect::<Vec<f64>>(),
                ModelInput::TabularBatch(rows) => {
                    if rows.is_empty() {
                        return Err(ModelError::InvalidInput("Empty batch".into()));
                    }
                    rows[0].iter().map(|x| *x as f64).collect()
                }
                _ => {
                    return Err(ModelError::InvalidInput(
                        "Classical models require Tabular or TabularBatch input".into(),
                    ))
                }
            };
            outputs.push(predict_with_artifact(artifact, &features, input)?);
        }
        Ok(outputs)
    }

    fn unload(&mut self) -> Result<(), ModelError> {
        self.artifact = None;
        self.scaler = None;
        self.metadata = None;
        Ok(())
    }

    fn is_loaded(&self) -> bool {
        self.artifact.is_some()
    }

    fn metadata(&self) -> Option<&InferenceMetadata> {
        self.metadata.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_classical_engine_not_loaded() {
        let engine = ClassicalInferenceEngine::new();
        assert!(!engine.is_loaded());
        assert!(engine.metadata().is_none());
    }

    #[test]
    fn test_classical_engine_predict_without_load() {
        let engine = ClassicalInferenceEngine::new();
        let result = engine.predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]));
        assert!(result.is_err());
    }

    #[test]
    fn test_classical_engine_load_predict_unload() {
        // Create a temporary artifact file
        let artifact = TrainedArtifact::LinearRegression {
            weights: vec![1.0, 2.0, 3.0],
            intercept: 0.5,
        };
        let dir = std::env::temp_dir().join("ml_tooling_test_classical_engine");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("linreg.json");
        let data = serde_json::to_string_pretty(&artifact).unwrap();
        std::fs::write(&path, &data).unwrap();

        let mut engine = ClassicalInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        assert!(engine.is_loaded());
        let meta = engine.metadata().unwrap();
        assert_eq!(meta.model_kind_id, "classical-linear-regression");
        assert_eq!(meta.output_type, "regression");
        assert_eq!(meta.artifact_format, ArtifactFormat::Json);

        // Predict: 1*1 + 2*2 + 3*3 + 0.5 = 14.5
        let output = engine
            .predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]))
            .unwrap();
        match output {
            ModelOutput::Regression(v) => assert!((v - 14.5).abs() < 1e-9),
            _ => unreachable!("Expected Regression output"),
        }

        // Batch predict
        let outputs = engine
            .predict_batch(vec![
                ModelInput::Tabular(vec![1.0, 2.0, 3.0]),
                ModelInput::Tabular(vec![0.0, 0.0, 0.0]),
            ])
            .unwrap();
        assert_eq!(outputs.len(), 2);

        // Unload
        engine.unload().unwrap();
        assert!(!engine.is_loaded());
        assert!(engine.metadata().is_none());

        // Cleanup
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_classical_engine_classification() {
        let artifact = TrainedArtifact::LogisticRegression {
            weights: vec![vec![1.0, 0.0], vec![0.0, 1.0]],
            intercepts: vec![0.0, 0.0],
            classes: vec!["cat".into(), "dog".into()],
        };
        let dir = std::env::temp_dir().join("ml_tooling_test_classical_class");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("logreg.json");
        std::fs::write(&path, serde_json::to_string(&artifact).unwrap()).unwrap();

        let mut engine = ClassicalInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        let output = engine.predict(ModelInput::Tabular(vec![5.0, 1.0])).unwrap();
        match output {
            ModelOutput::Classification {
                class,
                probabilities,
            } => {
                assert!(!class.is_empty());
                assert_eq!(probabilities.len(), 2);
            }
            _ => unreachable!("Expected Classification output"),
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_classical_engine_stream_not_supported() {
        let engine = ClassicalInferenceEngine::new();
        let result = engine.predict_stream(ModelInput::Tabular(vec![1.0]));
        assert!(result.is_err());
    }
}
