#![cfg(feature = "inference")]
//! Integration tests for the inference module (SP7).
//!
//! These tests verify end-to-end workflows:
//!
//! 1. InferenceEngine trait with mock engine
//! 2. Classical: create artifact -> load -> predict -> unload
//! 3. Burn: create MLP artifact -> load -> predict -> unload
//! 4. ONNX: export classical model -> load ONNX -> predict (round-trip)
//! 5. Preprocessing pipeline replay: apply pipeline -> predict
//! 6. ModelRegistry: CRUD operations
//! 7. PretrainedRegistry: register -> find -> load

#![cfg(feature = "inference")]

use product_os_models::core::traits::ArtifactFormat;
use product_os_models::core::types::{ModelError, ModelInput, ModelOutput};
use product_os_models::inference::engine::{InferenceEngine, InferenceMetadata};

// ---------------------------------------------------------------------------
// 1. InferenceEngine trait -- mock engine
// ---------------------------------------------------------------------------

struct MockEngine {
    loaded: bool,
    metadata: Option<InferenceMetadata>,
}

impl MockEngine {
    fn new() -> Self {
        Self {
            loaded: false,
            metadata: None,
        }
    }
}

impl InferenceEngine for MockEngine {
    fn load(&mut self, _artifact_path: &str) -> Result<(), ModelError> {
        self.metadata = Some(InferenceMetadata {
            model_kind_id: "mock".to_string(),
            input_schema: vec!["x1".into(), "x2".into()],
            output_type: "regression".to_string(),
            artifact_format: ArtifactFormat::Json,
            preprocessing_pipeline_id: None,
        });
        self.loaded = true;
        Ok(())
    }

    fn predict(&self, input: ModelInput) -> Result<ModelOutput, ModelError> {
        if !self.loaded {
            return Err(ModelError::InferenceError("Not loaded".into()));
        }
        match input {
            ModelInput::Tabular(v) => {
                let sum: f64 = v.iter().map(|x| *x as f64).sum();
                Ok(ModelOutput::Regression(sum))
            }
            _ => Err(ModelError::InvalidInput("Expected Tabular".into())),
        }
    }

    fn unload(&mut self) -> Result<(), ModelError> {
        self.loaded = false;
        self.metadata = None;
        Ok(())
    }

    fn is_loaded(&self) -> bool {
        self.loaded
    }

    fn metadata(&self) -> Option<&InferenceMetadata> {
        self.metadata.as_ref()
    }
}

#[test]
fn test_mock_engine_lifecycle() {
    let mut engine = MockEngine::new();
    assert!(!engine.is_loaded());
    assert!(engine.metadata().is_none());

    // Load
    engine.load("dummy_path").unwrap();
    assert!(engine.is_loaded());
    assert_eq!(engine.metadata().unwrap().model_kind_id, "mock");
    assert_eq!(engine.metadata().unwrap().input_schema.len(), 2);

    // Predict
    let output = engine
        .predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]))
        .unwrap();
    match output {
        ModelOutput::Regression(v) => assert!((v - 6.0).abs() < 1e-9),
        _ => unreachable!("Expected Regression"),
    }

    // Batch predict (default implementation)
    let outputs = engine
        .predict_batch(vec![
            ModelInput::Tabular(vec![1.0]),
            ModelInput::Tabular(vec![10.0]),
        ])
        .unwrap();
    assert_eq!(outputs.len(), 2);

    // Stream predict (default: single result via channel)
    let rx = engine
        .predict_stream(ModelInput::Tabular(vec![1.0]))
        .unwrap();
    let output = rx.recv().unwrap().unwrap();
    match output {
        ModelOutput::Regression(v) => assert!((v - 1.0).abs() < 1e-9), // mock sums input: [1.0] -> 1.0
        _ => unreachable!("Expected Regression"),
    }

    // Unload
    engine.unload().unwrap();
    assert!(!engine.is_loaded());
}

// ---------------------------------------------------------------------------
// 2. Classical engine round-trip
// ---------------------------------------------------------------------------

#[cfg(feature = "classical")]
mod classical_tests {
    use super::*;
    use product_os_models::classical::adapter::TrainedArtifact;
    use product_os_models::inference::ClassicalInferenceEngine;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("ml_tooling_integ_{}", name));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn cleanup(p: &std::path::Path) {
        let _ = std::fs::remove_dir_all(p);
    }

    #[test]
    fn test_classical_linear_regression_roundtrip() {
        let dir = temp_dir("classical_lr");
        let path = dir.join("model.json");

        // Create artifact
        let artifact = TrainedArtifact::LinearRegression {
            weights: vec![2.0, -1.0, 0.5],
            intercept: 1.0,
        };
        std::fs::write(&path, serde_json::to_string(&artifact).unwrap()).unwrap();

        // Load and predict
        let mut engine = ClassicalInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        // y = 2*1 + (-1)*2 + 0.5*3 + 1 = 2 - 2 + 1.5 + 1 = 2.5
        let output = engine
            .predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]))
            .unwrap();
        match output {
            ModelOutput::Regression(v) => assert!((v - 2.5).abs() < 1e-9),
            _ => unreachable!("Expected Regression"),
        }

        cleanup(&dir);
    }

    #[test]
    fn test_classical_logistic_regression_roundtrip() {
        let dir = temp_dir("classical_logreg");
        let path = dir.join("model.json");

        let artifact = TrainedArtifact::LogisticRegression {
            weights: vec![
                vec![2.0, 0.0, 0.0, 0.0],
                vec![0.0, 2.0, 0.0, 0.0],
                vec![0.0, 0.0, 2.0, 0.0],
            ],
            intercepts: vec![0.0, 0.0, 0.0],
            classes: vec!["setosa".into(), "versicolor".into(), "virginica".into()],
        };
        std::fs::write(&path, serde_json::to_string(&artifact).unwrap()).unwrap();

        let mut engine = ClassicalInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        let meta = engine.metadata().unwrap();
        assert_eq!(meta.model_kind_id, "classical-logistic-regression");
        assert_eq!(meta.output_type, "classification");

        let output = engine
            .predict(ModelInput::Tabular(vec![5.0, 1.0, 0.5, 0.2]))
            .unwrap();
        match output {
            ModelOutput::Classification {
                class,
                probabilities,
            } => {
                assert_eq!(class, "setosa"); // highest score on first feature
                assert_eq!(probabilities.len(), 3);
                let sum: f64 = probabilities.iter().map(|(_, p)| p).sum();
                assert!((sum - 1.0).abs() < 1e-6);
            }
            _ => unreachable!("Expected Classification"),
        }

        cleanup(&dir);
    }

    #[test]
    fn test_classical_kmeans_roundtrip() {
        let dir = temp_dir("classical_kmeans");
        let path = dir.join("model.json");

        let artifact = TrainedArtifact::KMeans {
            centroids: vec![vec![0.0, 0.0], vec![10.0, 10.0], vec![20.0, 20.0]],
        };
        std::fs::write(&path, serde_json::to_string(&artifact).unwrap()).unwrap();

        let mut engine = ClassicalInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        let output = engine.predict(ModelInput::Tabular(vec![9.0, 9.0])).unwrap();
        match output {
            ModelOutput::Cluster(c) => assert_eq!(c, 1), // closest to centroid 1
            _ => unreachable!("Expected Cluster"),
        }

        cleanup(&dir);
    }

    #[test]
    fn test_classical_batch_prediction() {
        let dir = temp_dir("classical_batch");
        let path = dir.join("model.json");

        let artifact = TrainedArtifact::LinearRegression {
            weights: vec![1.0],
            intercept: 0.0,
        };
        std::fs::write(&path, serde_json::to_string(&artifact).unwrap()).unwrap();

        let mut engine = ClassicalInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        let outputs = engine
            .predict_batch(vec![
                ModelInput::Tabular(vec![1.0]),
                ModelInput::Tabular(vec![2.0]),
                ModelInput::Tabular(vec![3.0]),
            ])
            .unwrap();
        assert_eq!(outputs.len(), 3);

        match &outputs[0] {
            ModelOutput::Regression(v) => assert!((v - 1.0).abs() < 1e-9),
            _ => unreachable!("Expected Regression"),
        }
        match &outputs[2] {
            ModelOutput::Regression(v) => assert!((v - 3.0).abs() < 1e-9),
            _ => unreachable!("Expected Regression"),
        }

        cleanup(&dir);
    }
}

// ---------------------------------------------------------------------------
// 3. Burn engine round-trip
// ---------------------------------------------------------------------------

#[cfg(feature = "dl-mlp")]
mod burn_tests {
    use super::*;
    use product_os_models::inference::BurnInferenceEngine;

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("ml_tooling_integ_{}", name));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn cleanup(p: &std::path::Path) {
        let _ = std::fs::remove_dir_all(p);
    }

    /// Create a test MLP artifact JSON.
    fn make_mlp_artifact(
        input_dim: usize,
        hidden: Vec<usize>,
        output_dim: usize,
        task: &str,
        labels: Option<Vec<String>>,
    ) -> String {
        let task_json = match task {
            "regression" => serde_json::json!("Regression"),
            "classification" => {
                serde_json::json!({"MultiClassification": {"n_classes": output_dim}})
            }
            _ => serde_json::json!("Regression"),
        };
        serde_json::json!({
            "config": {
                "input_dim": input_dim,
                "hidden_layers": hidden,
                "output_dim": output_dim,
                "activation": "ReLU",
                "dropout": null,
                "batch_norm": false,
                "task": task_json,
            },
            "class_labels": labels,
        })
        .to_string()
    }

    #[test]
    fn test_burn_mlp_classification_roundtrip() {
        let dir = temp_dir("burn_cls");
        let path = dir.join("mlp.json");
        let json = make_mlp_artifact(
            4,
            vec![8, 4],
            3,
            "classification",
            Some(vec!["A".into(), "B".into(), "C".into()]),
        );
        std::fs::write(&path, &json).unwrap();

        let mut engine = BurnInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        assert!(engine.is_loaded());
        assert_eq!(engine.metadata().unwrap().model_kind_id, "dl-mlp");
        assert_eq!(engine.metadata().unwrap().output_type, "classification");

        let output = engine
            .predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0, 4.0]))
            .unwrap();
        match output {
            ModelOutput::Classification {
                class,
                probabilities,
            } => {
                assert!(!class.is_empty());
                assert_eq!(probabilities.len(), 3);
                let sum: f64 = probabilities.iter().map(|(_, p)| p).sum();
                assert!((sum - 1.0).abs() < 1e-5);
            }
            _ => unreachable!("Expected Classification"),
        }

        cleanup(&dir);
    }

    #[test]
    fn test_burn_mlp_regression_roundtrip() {
        let dir = temp_dir("burn_reg");
        let path = dir.join("mlp.json");
        let json = make_mlp_artifact(3, vec![4], 1, "regression", None);
        std::fs::write(&path, &json).unwrap();

        let mut engine = BurnInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        let output = engine
            .predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]))
            .unwrap();
        match output {
            ModelOutput::Regression(_) => {} // value depends on random init
            _ => unreachable!("Expected Regression"),
        }

        cleanup(&dir);
    }

    #[test]
    fn test_burn_batch_prediction() {
        let dir = temp_dir("burn_batch");
        let path = dir.join("mlp.json");
        let json = make_mlp_artifact(
            2,
            vec![4],
            2,
            "classification",
            Some(vec!["yes".into(), "no".into()]),
        );
        std::fs::write(&path, &json).unwrap();

        let mut engine = BurnInferenceEngine::new();
        engine.load(path.to_str().unwrap()).unwrap();

        let outputs = engine
            .predict_batch(vec![
                ModelInput::Tabular(vec![1.0, 2.0]),
                ModelInput::Tabular(vec![3.0, 4.0]),
                ModelInput::Tabular(vec![5.0, 6.0]),
            ])
            .unwrap();
        assert_eq!(outputs.len(), 3);

        for output in &outputs {
            match output {
                ModelOutput::Classification { probabilities, .. } => {
                    assert_eq!(probabilities.len(), 2);
                }
                _ => unreachable!("Expected Classification"),
            }
        }

        cleanup(&dir);
    }
}

// ---------------------------------------------------------------------------
// 4. ONNX export and load round-trip
// ---------------------------------------------------------------------------

#[cfg(all(feature = "onnx", feature = "classical"))]
mod onnx_roundtrip_tests {
    use super::*;
    use product_os_models::classical::adapter::TrainedArtifact;
    use product_os_models::inference::{export_to_onnx, OnnxInferenceEngine};

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("ml_tooling_integ_{}", name));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn cleanup(p: &std::path::Path) {
        let _ = std::fs::remove_dir_all(p);
    }

    #[test]
    fn test_export_load_predict_linear_regression() {
        let dir = temp_dir("onnx_lr_roundtrip");
        let artifact_path = dir.join("model.json");
        let onnx_path = dir.join("model.onnx.json");

        // 1. Create artifact
        let artifact = TrainedArtifact::LinearRegression {
            weights: vec![1.0, 2.0, 3.0],
            intercept: 0.5,
        };
        std::fs::write(&artifact_path, serde_json::to_string(&artifact).unwrap()).unwrap();

        // 2. Export to ONNX
        export_to_onnx(
            "classical-linear-regression",
            artifact_path.to_str().unwrap(),
            onnx_path.to_str().unwrap(),
            &[("features".into(), vec![3])],
        )
        .unwrap();

        assert!(onnx_path.exists());

        // 3. Load ONNX and predict
        let mut engine = OnnxInferenceEngine::new();
        engine.load(onnx_path.to_str().unwrap()).unwrap();

        assert!(engine.is_loaded());
        assert_eq!(
            engine.metadata().unwrap().artifact_format,
            ArtifactFormat::ONNX
        );

        // y = 1*1 + 2*2 + 3*3 + 0.5 = 14.5
        let output = engine
            .predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]))
            .unwrap();
        match output {
            ModelOutput::Regression(v) => assert!((v - 14.5).abs() < 1e-4),
            _ => unreachable!("Expected Regression"),
        }

        cleanup(&dir);
    }

    #[test]
    fn test_export_load_predict_logistic_regression() {
        let dir = temp_dir("onnx_logreg_roundtrip");
        let artifact_path = dir.join("model.json");
        let onnx_path = dir.join("model.onnx.json");

        // 1. Create artifact
        let artifact = TrainedArtifact::LogisticRegression {
            weights: vec![vec![1.0, 0.0], vec![0.0, 1.0]],
            intercepts: vec![0.0, 0.0],
            classes: vec!["cat".into(), "dog".into()],
        };
        std::fs::write(&artifact_path, serde_json::to_string(&artifact).unwrap()).unwrap();

        // 2. Export
        export_to_onnx(
            "classical-logistic-regression",
            artifact_path.to_str().unwrap(),
            onnx_path.to_str().unwrap(),
            &[],
        )
        .unwrap();

        // 3. Load and predict
        let mut engine = OnnxInferenceEngine::new();
        engine.load(onnx_path.to_str().unwrap()).unwrap();

        let output = engine.predict(ModelInput::Tabular(vec![5.0, 1.0])).unwrap();
        match output {
            ModelOutput::Classification {
                class,
                probabilities,
            } => {
                assert_eq!(class, "cat");
                assert_eq!(probabilities.len(), 2);
            }
            _ => unreachable!("Expected Classification"),
        }

        cleanup(&dir);
    }
}

// ---------------------------------------------------------------------------
// 5. Preprocessing pipeline replay
// ---------------------------------------------------------------------------

#[cfg(feature = "preprocessing")]
mod pipeline_replay_tests {
    use super::*;
    use product_os_models::inference::engine::InferenceEngine;
    use product_os_models::inference::PreprocessedInferenceEngine;

    /// A mock engine that returns the sum of input features.
    struct SumEngine {
        loaded: bool,
    }

    impl InferenceEngine for SumEngine {
        fn load(&mut self, _path: &str) -> Result<(), ModelError> {
            self.loaded = true;
            Ok(())
        }

        fn predict(&self, input: ModelInput) -> Result<ModelOutput, ModelError> {
            match input {
                ModelInput::Tabular(v) => {
                    let sum: f64 = v.iter().map(|x| *x as f64).sum();
                    Ok(ModelOutput::Regression(sum))
                }
                _ => Err(ModelError::InvalidInput("Expected Tabular".into())),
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
    fn test_pipeline_replay_passthrough() {
        let mut engine = PreprocessedInferenceEngine::new(
            Box::new(SumEngine { loaded: false }),
            None, // no pipeline
        );
        engine.load("dummy").unwrap();

        let output = engine
            .predict(ModelInput::Tabular(vec![1.0, 2.0, 3.0]))
            .unwrap();
        match output {
            ModelOutput::Regression(v) => assert!((v - 6.0).abs() < 1e-9),
            _ => unreachable!("Expected Regression"),
        }
    }
}

// ---------------------------------------------------------------------------
// 6. ModelRegistry CRUD - removed: registry module moved out
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 7. PretrainedRegistry
// ---------------------------------------------------------------------------

mod pretrained_tests {
    use product_os_models::core::traits::ArtifactFormat;
    use product_os_models::inference::pretrained::*;

    #[test]
    fn test_pretrained_registry_lifecycle() {
        let mut registry = PretrainedRegistry::new();
        assert!(registry.list().is_empty());

        registry.register(PretrainedModelInfo {
            id: "test-model".into(),
            name: "Test Model".into(),
            model_kind_id: "classical-linear-regression".into(),
            source: PretrainedSource::LocalPath("/tmp/test".into()),
            format: ArtifactFormat::Json,
            description: "A test".into(),
            size_mb: 0.01,
        });

        assert_eq!(registry.list().len(), 1);
        assert!(registry.find("test-model").is_some());
        assert!(registry.find("nonexistent").is_none());
    }

    #[test]
    fn test_default_registry_has_entries() {
        let registry = PretrainedRegistry::default_registry();
        assert!(!registry.list().is_empty());

        for model in registry.list() {
            assert!(!model.id.is_empty());
            assert!(!model.name.is_empty());
            assert!(!model.model_kind_id.is_empty());
        }
    }

    #[test]
    fn test_pretrained_load_from_local() {
        let dir = std::env::temp_dir().join("ml_tooling_integ_pretrained");
        let source_dir = dir.join("source");
        let target_dir = dir.join("target");
        std::fs::create_dir_all(&source_dir).unwrap();

        let source_file = source_dir.join("model.json");
        std::fs::write(&source_file, r#"{"type":"test"}"#).unwrap();

        let info = PretrainedModelInfo {
            id: "local-test".into(),
            name: "Local Test".into(),
            model_kind_id: "test".into(),
            source: PretrainedSource::LocalPath(source_file.to_str().unwrap().to_string()),
            format: ArtifactFormat::Json,
            description: "test".into(),
            size_mb: 0.01,
        };

        let result = load_pretrained(&info, &target_dir).unwrap();
        assert!(std::path::Path::new(&result).exists());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
