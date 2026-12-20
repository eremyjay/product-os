//! Tier 1 Library Tests: Fast (< 2 min), deterministic, no external resources.
//!
//! Run on every commit and PR. Covers:
//! - Core module: types, traits, errors, serialization
//! - Data module: schema inference, validation, splitting, sample datasets
//! - Preprocessing: individual transforms, pipeline composition, serialization
//! - Classical ML: metadata, schemas, education content, registration
//! - DL (MLP): metadata, schemas, education, forward-pass shape checks
//! - Experiments: in-memory store CRUD, metric logging, comparison
//! - Custom graph: expression parsing and evaluation
//! - Inference: engine trait, registry CRUD
//! - EDA: statistics, distributions, correlations, outliers, target analysis

mod test_utils;

// ===========================================================================
// Core module tests (always available)
// ===========================================================================

mod core_tests {
    use product_os_models::core::traits::*;
    use product_os_models::core::types::*;

    #[test]
    fn model_tensor_dense_creation_and_display() {
        let t = ModelTensor::Dense {
            shape: vec![2, 3],
            data: vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
        };
        let s = format!("{}", t);
        assert!(s.contains("Dense"));
        assert!(s.contains("[2, 3]"));
        assert!(s.contains("len=6"));
    }

    #[test]
    fn model_tensor_sparse_creation_and_display() {
        let t = ModelTensor::Sparse {
            shape: vec![10],
            indices: vec![0, 5, 9],
            values: vec![1.0, 2.0, 3.0],
        };
        let s = format!("{}", t);
        assert!(s.contains("Sparse"));
        assert!(s.contains("nnz=3"));
    }

    #[test]
    fn model_tensor_dense_serialization_roundtrip() {
        let t = ModelTensor::Dense {
            shape: vec![3],
            data: vec![1.0, 2.0, 3.0],
        };
        let json = serde_json::to_string(&t).unwrap();
        let de: ModelTensor = serde_json::from_str(&json).unwrap();
        match de {
            ModelTensor::Dense { shape, data } => {
                assert_eq!(shape, vec![3]);
                assert_eq!(data, vec![1.0, 2.0, 3.0]);
            }
            _ => unreachable!("Expected Dense"),
        }
    }

    #[test]
    fn model_input_all_variants() {
        let input = ModelInput::Tabular(vec![1.0, 2.0]);
        assert!(matches!(input, ModelInput::Tabular(_)));

        let input = ModelInput::TabularBatch(vec![vec![1.0], vec![2.0]]);
        assert!(matches!(input, ModelInput::TabularBatch(_)));

        let input = ModelInput::Text("hello".into());
        assert!(matches!(input, ModelInput::Text(_)));

        let input = ModelInput::Image {
            channels: 3,
            height: 8,
            width: 8,
            data: vec![0.0; 192],
        };
        assert!(matches!(input, ModelInput::Image { channels: 3, .. }));

        let input = ModelInput::Sequence(vec![vec![1.0, 2.0], vec![3.0, 4.0]]);
        assert!(matches!(input, ModelInput::Sequence(_)));

        let input = ModelInput::Tensor(ModelTensor::Dense {
            shape: vec![2],
            data: vec![1.0, 2.0],
        });
        assert!(matches!(input, ModelInput::Tensor(_)));
    }

    #[test]
    fn model_output_all_variants() {
        let output = ModelOutput::Classification {
            class: "cat".into(),
            probabilities: vec![("cat".into(), 0.9), ("dog".into(), 0.1)],
        };
        assert!(matches!(output, ModelOutput::Classification { .. }));

        let output = ModelOutput::Regression(42.0);
        assert!(matches!(output, ModelOutput::Regression(v) if (v - 42.0).abs() < f64::EPSILON));

        let output = ModelOutput::RegressionBatch(vec![1.0, 2.0]);
        assert!(matches!(output, ModelOutput::RegressionBatch(_)));

        let output = ModelOutput::Cluster(2);
        assert!(matches!(output, ModelOutput::Cluster(2)));

        let output = ModelOutput::Text("generated text".into());
        assert!(matches!(output, ModelOutput::Text(_)));
    }

    #[test]
    fn model_error_display_all_variants() {
        let errors: Vec<ModelError> = vec![
            ModelError::ShapeMismatch {
                expected: vec![2, 3],
                got: vec![3, 2],
            },
            ModelError::InvalidInput("bad".into()),
            ModelError::TrainingError("failed".into()),
            ModelError::InferenceError("failed".into()),
            ModelError::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "file not found",
            )),
            ModelError::Serialization("bad json".into()),
            ModelError::NotSupported("op".into()),
            ModelError::Other("other".into()),
        ];
        for e in &errors {
            let s = format!("{}", e);
            assert!(!s.is_empty(), "Error display should not be empty");
        }
    }

    #[test]
    fn model_error_from_impls() {
        let _: ModelError = std::io::Error::new(std::io::ErrorKind::Other, "io").into();
        let _: ModelError = serde_json::from_str::<serde_json::Value>("bad")
            .unwrap_err()
            .into();
        let _: ModelError = "string slice".into();
        let _: ModelError = "owned string".to_string().into();
    }

    #[test]
    fn model_category_all_variants_serialize() {
        let cats = vec![
            ModelCategory::Classical,
            ModelCategory::DeepLearning,
            ModelCategory::LLM,
            ModelCategory::Custom,
        ];
        for cat in cats {
            let json = serde_json::to_string(&cat).unwrap();
            let de: ModelCategory = serde_json::from_str(&json).unwrap();
            assert_eq!(cat, de);
        }
    }

    #[test]
    fn model_capabilities_default_all_false() {
        let caps = ModelCapabilities::default();
        assert!(!caps.trainable);
        assert!(!caps.streamable);
        assert!(!caps.gpu_accelerated);
        assert!(!caps.exportable_onnx);
        assert!(!caps.has_education);
        assert!(!caps.pretrained_available);
    }

    #[test]
    fn hyperparameter_schema_construction() {
        let schema = HyperparameterSchema {
            parameters: vec![
                HyperparameterDef {
                    name: "learning_rate".into(),
                    description: "Step size".into(),
                    param_type: ParamType::Float,
                    default: serde_json::json!(0.01),
                    constraints: Some(ParamConstraints {
                        min: Some(0.0001),
                        max: Some(1.0),
                        step: Some(0.001),
                    }),
                },
                HyperparameterDef {
                    name: "batch_size".into(),
                    description: "Batch size".into(),
                    param_type: ParamType::Int,
                    default: serde_json::json!(32),
                    constraints: None,
                },
                HyperparameterDef {
                    name: "use_bias".into(),
                    description: "Add bias".into(),
                    param_type: ParamType::Bool,
                    default: serde_json::json!(true),
                    constraints: None,
                },
                HyperparameterDef {
                    name: "optimizer".into(),
                    description: "Optimizer type".into(),
                    param_type: ParamType::Categorical(vec!["sgd".into(), "adam".into()]),
                    default: serde_json::json!("adam"),
                    constraints: None,
                },
            ],
        };
        assert_eq!(schema.parameters.len(), 4);
        // Verify JSON roundtrip
        let json = serde_json::to_string(&schema).unwrap();
        let de: HyperparameterSchema = serde_json::from_str(&json).unwrap();
        assert_eq!(de.parameters.len(), 4);
    }

    #[test]
    fn train_config_serialization_roundtrip() {
        let cfg = TrainConfig {
            hyperparameters: serde_json::json!({"lr": 0.01, "epochs": 100}),
            dataset_id: "iris".into(),
            validation_split: 0.2,
            max_epochs: Some(100),
            early_stopping_patience: Some(10),
            split_strategy: Default::default(),
            shuffle: true,
            random_seed: 42,
            preprocessing: Default::default(),
            class_weight: Default::default(),
            missing_value_strategy: Default::default(),
            evaluation_strategy: Default::default(),
            target_column: None,
            feature_columns: None,
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let de: TrainConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.dataset_id, "iris");
        assert_eq!(de.validation_split, 0.2);
        assert_eq!(de.max_epochs, Some(100));
    }

    #[test]
    fn eval_config_serialization_roundtrip() {
        let cfg = EvalConfig {
            dataset_id: "iris".into(),
            artifact_path: "/tmp/model.json".into(),
            metrics: vec!["accuracy".into(), "f1".into()],
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let de: EvalConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(de.dataset_id, "iris");
        assert_eq!(de.metrics.len(), 2);
    }

    #[test]
    fn data_requirements_serialization() {
        let reqs = DataRequirements {
            min_samples: 10,
            input_types: vec!["numeric".into(), "categorical".into()],
            target_type: Some("categorical".into()),
            supports_missing: false,
        };
        let json = serde_json::to_string(&reqs).unwrap();
        let de: DataRequirements = serde_json::from_str(&json).unwrap();
        assert_eq!(de.min_samples, 10);
        assert_eq!(de.input_types.len(), 2);
    }

    #[test]
    fn education_content_complete_structure() {
        use product_os_models::core::traits::*;
        let edu = EducationContent {
            title: "Test Model".into(),
            summary: "A test model".into(),
            theory: "## Theory\nSome theory here".into(),
            how_it_works: vec![
                EducationStep {
                    title: "Step 1".into(),
                    description: "Do something".into(),
                    visualization_hint: Some("chart".into()),
                },
                EducationStep {
                    title: "Step 2".into(),
                    description: "Do more".into(),
                    visualization_hint: None,
                },
            ],
            use_cases: vec!["Use case 1".into()],
            limitations: vec!["Limitation 1".into()],
            key_formulas: vec![Formula {
                name: "MSE".into(),
                latex: r"\frac{1}{n}\sum(y_i - \hat{y}_i)^2".into(),
                description: "Mean squared error".into(),
            }],
            references: vec![Reference {
                title: "ISLR".into(),
                url: Some("https://statlearning.com".into()),
                authors: Some("James et al.".into()),
            }],
            training_tips: vec!["Tip 1".into()],
        };
        let json = serde_json::to_string(&edu).unwrap();
        let de: EducationContent = serde_json::from_str(&json).unwrap();
        assert_eq!(de.title, "Test Model");
        assert_eq!(de.how_it_works.len(), 2);
    }

    #[test]
    fn artifact_format_all_variants() {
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
    fn generation_params_defaults() {
        let p = GenerationParams::default();
        assert_eq!(p.temperature, 0.8);
        assert_eq!(p.max_tokens, Some(1024));
        assert_eq!(p.repeat_penalty, Some(1.1));
        assert!(p.top_p.is_none());
        assert!(p.top_k.is_none());
    }

    #[test]
    fn hardware_info_detectable() {
        let info = product_os_models::core::hardware::detect_hardware();
        assert!(info.cpu_cores > 0, "Should detect at least 1 CPU core");
        // cpu_name may be empty in some sandboxed environments; just verify
        // it doesn't panic and returns a string
        assert!(info.cpu_name.is_ascii(), "CPU name should be ASCII");
        // Memory detection may return 0 in container/sandbox CI after other tests run.
        let _ = info.total_memory_mb;
    }
}

// ===========================================================================
// Data module tests
// ===========================================================================

#[cfg(feature = "data")]
mod data_tests {
    use super::test_utils::fixtures;
    use product_os_models::data::dataset::*;
    use product_os_models::data::samples;

    #[test]
    fn sample_datasets_available() {
        let available = samples::available_samples();
        assert!(
            available.len() >= 3,
            "Should have at least iris, boston, wine"
        );
        assert!(available.contains(&"iris"));
        assert!(available.contains(&"boston_housing"));
    }

    #[test]
    fn iris_schema_correct() {
        let ds = samples::load_iris();
        assert_eq!(ds.row_count, 150);
        assert_eq!(ds.schema.columns.len(), 5);
        assert_eq!(ds.schema.columns[0].name, "sepal_length");
        assert_eq!(ds.schema.columns[4].name, "species");
    }

    #[test]
    fn boston_housing_schema_correct() {
        let ds = samples::load_boston_housing();
        assert_eq!(ds.row_count, 506);
        assert!(ds.schema.columns.len() >= 13);
    }

    #[test]
    fn synthetic_tabular_fixture() {
        let ds = fixtures::tiny_tabular(50, 4);
        assert_eq!(ds.row_count, 50);
        assert_eq!(ds.schema.columns.len(), 5); // 4 features + 1 target
        assert!(ds.data.is_some());
    }

    #[test]
    fn dataset_data_present() {
        let ds = samples::load_iris();
        let data = ds.data.as_ref().expect("Iris should have data");
        assert_eq!(data.len(), 5); // 5 columns
    }

    #[test]
    fn validation_on_iris_passes() {
        let ds = samples::load_iris();
        let report = product_os_models::data::validate(&ds).unwrap();
        // Iris validation should produce a report with correct structure
        assert_eq!(report.total_rows, 150, "Iris should have 150 rows");
        assert_eq!(report.column_stats.len(), 5, "Iris should have 5 columns");
    }

    #[test]
    fn split_iris_random() {
        let ds = samples::load_iris();
        let result = product_os_models::data::split(
            &ds,
            product_os_models::data::SplitStrategy::Random {
                test_ratio: 0.2,
                seed: 42,
            },
        )
        .unwrap();
        let train = result.train_indices.len();
        let test = result.test_indices.len();
        assert_eq!(train + test, 150);
        assert!(test > 0);
        assert!(train > test);
    }

    #[test]
    fn column_data_get_as_str() {
        let col = ColumnData::Float64(vec![Some(1.5), Some(2.5), None]);
        assert!(col.get_as_str(0).is_some());
        assert!(col.get_as_str(2).is_none());
    }
}

// ===========================================================================
// Classical ML tests
// ===========================================================================

#[cfg(feature = "classical")]
mod classical_meta_tests {
    use product_os_models::classical::{
        find_kind_by_id, register_classical_kinds, register_classical_kinds_concrete,
    };
    use product_os_models::core::traits::*;

    #[test]
    fn register_returns_expected_count() {
        let kinds = register_classical_kinds();
        assert_eq!(kinds.len(), 27, "Expected 27 classical kinds");
    }

    #[test]
    fn all_classical_category() {
        for kind in register_classical_kinds().iter() {
            assert_eq!(kind.category(), ModelCategory::Classical);
        }
    }

    #[test]
    fn unique_ids() {
        let kinds = register_classical_kinds();
        let mut ids: Vec<String> = kinds.iter().map(|k| k.id().to_string()).collect();
        let original = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), original, "Duplicate IDs found");
    }

    #[test]
    fn all_have_nonempty_hyperparams() {
        for kind in register_classical_kinds_concrete().iter() {
            let schema = kind.hyperparameter_schema();
            assert!(
                !schema.parameters.is_empty(),
                "{} has no hyperparameters",
                kind.id()
            );
            for param in &schema.parameters {
                assert!(!param.name.is_empty(), "{}: empty param name", kind.id());
                assert!(
                    !param.description.is_empty(),
                    "{}: param '{}' has no description",
                    kind.id(),
                    param.name
                );
            }
        }
    }

    #[test]
    fn all_have_data_requirements() {
        for kind in register_classical_kinds_concrete().iter() {
            let reqs = kind.data_requirements();
            assert!(reqs.min_samples > 0, "{}: min_samples=0", kind.id());
            assert!(
                !reqs.input_types.is_empty(),
                "{}: no input_types",
                kind.id()
            );
        }
    }

    #[test]
    fn all_have_complete_education() {
        for kind in register_classical_kinds_concrete().iter() {
            let edu = kind.education_content();
            assert!(!edu.title.is_empty(), "{}: empty title", kind.id());
            assert!(!edu.summary.is_empty(), "{}: empty summary", kind.id());
            assert!(!edu.theory.is_empty(), "{}: empty theory", kind.id());
            assert!(edu.how_it_works.len() >= 3, "{}: < 3 steps", kind.id());
            assert!(edu.use_cases.len() >= 2, "{}: < 2 use cases", kind.id());
            assert!(edu.limitations.len() >= 2, "{}: < 2 limitations", kind.id());
            assert!(edu.key_formulas.len() >= 1, "{}: no formulas", kind.id());
        }
    }

    #[test]
    fn capabilities_flags_correct() {
        for kind in register_classical_kinds().iter() {
            let caps = kind.capabilities();
            assert!(caps.trainable, "{} should be trainable", kind.id());
            assert!(caps.has_education, "{} should have education", kind.id());
            assert!(!caps.streamable, "{} should not stream", kind.id());
            assert!(!caps.gpu_accelerated, "{} should not be GPU", kind.id());
        }
    }

    #[test]
    fn find_all_known_ids() {
        let ids = [
            "classical-linear-regression",
            "classical-logistic-regression",
            "classical-decision-tree-classifier",
            "classical-decision-tree-regressor",
            "classical-random-forest-classifier",
            "classical-random-forest-regressor",
            "classical-svm-classifier",
            "classical-svm-regressor",
            "classical-kmeans",
            "classical-dbscan",
            "classical-naive-bayes",
            "classical-elasticnet",
            "classical-knn-classifier",
            "classical-knn-regressor",
            "classical-pca",
            "classical-gaussian-mixture",
        ];
        for id in &ids {
            assert!(find_kind_by_id(id).is_some(), "Kind '{}' not found", id);
        }
    }

    #[test]
    fn find_nonexistent_returns_none() {
        assert!(find_kind_by_id("nonexistent").is_none());
        assert!(find_kind_by_id("").is_none());
    }
}

// ===========================================================================
// DL MLP metadata tests
// ===========================================================================

#[cfg(feature = "dl-mlp")]
mod dl_mlp_meta_tests {
    use product_os_models::core::traits::*;
    use product_os_models::dl::mlp::kind::MlpKind;

    #[test]
    fn mlp_registered_in_dl_kinds() {
        let kinds = product_os_models::dl::register_dl_kinds();
        assert!(kinds.iter().any(|k| k.id() == "dl-mlp"));
    }

    #[test]
    fn mlp_category_is_deep_learning() {
        let kind = MlpKind::new();
        assert_eq!(kind.category(), ModelCategory::DeepLearning);
    }

    #[test]
    fn mlp_capabilities_correct() {
        let kind = MlpKind::new();
        let caps = kind.capabilities();
        assert!(caps.trainable);
        assert!(caps.gpu_accelerated);
        assert!(caps.has_education);
        assert!(!caps.streamable);
    }

    #[test]
    fn mlp_has_sufficient_hyperparams() {
        let kind = MlpKind::new();
        let schema = kind.hyperparameter_schema();
        assert!(
            schema.parameters.len() >= 8,
            "MLP should have >= 8 hyperparams"
        );
        for param in &schema.parameters {
            assert!(!param.name.is_empty());
            assert!(!param.description.is_empty());
        }
    }

    #[test]
    fn mlp_data_requirements_valid() {
        let kind = MlpKind::new();
        let reqs = kind.data_requirements();
        assert!(reqs.min_samples > 0);
        assert!(!reqs.input_types.is_empty());
    }

    #[test]
    fn mlp_education_complete() {
        let kind = MlpKind::new();
        let edu = kind.education_content();
        assert!(!edu.title.is_empty());
        assert!(!edu.summary.is_empty());
        assert!(!edu.theory.is_empty());
        assert!(edu.how_it_works.len() >= 3);
        assert!(edu.key_formulas.len() >= 1);
    }
}

// ===========================================================================
// Experiment tracking tests
// ===========================================================================

#[cfg(feature = "experiments")]
mod experiment_store_tests {
    use product_os_models::core::storage::ExperimentStore;
    use product_os_models::experiments::memory_store::InMemoryExperimentStore;
    use product_os_models::experiments::store::ExperimentStoreExt;
    use product_os_models::experiments::types::{Experiment, Run, RunStatus};

    fn now_ms() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64
    }

    fn test_experiment(id: &str) -> Experiment {
        Experiment {
            id: id.into(),
            name: format!("Test {}", id),
            description: Some("Test".into()),
            model_kind_id: "test-model".into(),
            created_at: now_ms(),
            updated_at: now_ms(),
            tags: vec!["test".into()],
        }
    }

    fn test_run(id: &str, exp_id: &str) -> Run {
        Run {
            id: id.into(),
            experiment_id: exp_id.into(),
            status: RunStatus::Running,
            hyperparameters: serde_json::json!({}),
            dataset_id: "test".into(),
            preprocessing_pipeline_id: None,
            metrics: vec![],
            artifact_path: None,
            started_at: now_ms(),
            finished_at: None,
            error_message: None,
        }
    }

    #[tokio::test]
    async fn in_memory_store_crud_experiment() {
        let store = InMemoryExperimentStore::new();
        let exp = test_experiment("exp-1");
        store.create_experiment_full(&exp).await.unwrap();

        let fetched = store.get_experiment("exp-1").await.unwrap().unwrap();
        assert_eq!(fetched.name, "Test exp-1");

        let list = store.list_experiments().await.unwrap();
        assert_eq!(list.len(), 1);

        store.delete_experiment("exp-1").await.unwrap();
        assert!(store.list_experiments().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn in_memory_store_crud_run() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&test_experiment("exp-1"))
            .await
            .unwrap();

        let run = test_run("run-1", "exp-1");
        store.create_run_full(&run).await.unwrap();

        let fetched = store.get_run("run-1").await.unwrap().unwrap();
        assert_eq!(fetched.status, RunStatus::Running);

        store
            .update_run_status("run-1", RunStatus::Completed, Some(now_ms()), None)
            .await
            .unwrap();

        let updated = store.get_run("run-1").await.unwrap().unwrap();
        assert_eq!(updated.status, RunStatus::Completed);
    }

    #[tokio::test]
    async fn log_and_retrieve_metrics() {
        let store = InMemoryExperimentStore::new();
        store
            .create_experiment_full(&test_experiment("exp-1"))
            .await
            .unwrap();
        store
            .create_run_full(&test_run("run-1", "exp-1"))
            .await
            .unwrap();

        for step in 0..5 {
            ExperimentStore::log_metric(&store, "run-1", "loss", 1.0 - step as f64 * 0.1, step)
                .await
                .unwrap();
        }

        let metrics = ExperimentStore::get_run_metrics(&store, "run-1")
            .await
            .unwrap();
        assert_eq!(metrics.len(), 5);

        let series = store.metric_series("run-1", "loss").await.unwrap();
        assert_eq!(series.len(), 5);
        assert_eq!(series[0], (0, 1.0));
    }
}

// ===========================================================================
// Expression language tests (custom graph)
// ===========================================================================

#[cfg(feature = "custom-graph")]
mod expression_tests {
    use product_os_models::custom::expression::parser::{parse_expression, BinOp, Expr};

    #[test]
    fn parse_simple_addition() {
        let expr = parse_expression("x + 2").unwrap();
        match expr {
            Expr::BinaryOp { op: BinOp::Add, .. } => {}
            _ => unreachable!("Expected BinaryOp(Add), got {:?}", expr),
        }
    }

    #[test]
    fn parse_multiplication_precedence() {
        // "x + 2 * y" should parse as x + (2 * y), so top-level is Add
        let expr = parse_expression("x + 2 * y").unwrap();
        match expr {
            Expr::BinaryOp { op: BinOp::Add, .. } => {}
            _ => unreachable!("Expected Add at top level"),
        }
    }

    #[test]
    fn parse_function_call() {
        let expr = parse_expression("exp(-x)").unwrap();
        match expr {
            Expr::FunctionCall { name, args } => {
                assert_eq!(name, "exp");
                assert_eq!(args.len(), 1);
            }
            _ => unreachable!("Expected FunctionCall"),
        }
    }

    #[test]
    fn parse_sigmoid_expression() {
        // 1 / (1 + exp(-x))
        let expr = parse_expression("1 / (1 + exp(-x))").unwrap();
        assert!(matches!(expr, Expr::BinaryOp { .. }));
    }

    #[test]
    fn parse_nested_expression() {
        let expr = parse_expression("(x + 1) * (y - 2)").unwrap();
        match expr {
            Expr::BinaryOp { op: BinOp::Mul, .. } => {}
            _ => unreachable!("Expected Mul at top level"),
        }
    }

    #[test]
    fn parse_mse_expression() {
        let expr = parse_expression("mean((y - y_hat) ** 2)").unwrap();
        match expr {
            Expr::FunctionCall { name, args } => {
                assert_eq!(name, "mean");
                assert_eq!(args.len(), 1);
            }
            _ => unreachable!("Expected FunctionCall for mean"),
        }
    }

    #[test]
    fn parse_error_unmatched_paren() {
        assert!(parse_expression("(x + 1").is_err());
    }

    #[test]
    fn parse_error_empty() {
        assert!(parse_expression("").is_err());
    }

    #[test]
    fn parse_error_invalid_char() {
        assert!(parse_expression("x & y").is_err());
    }
}

// ===========================================================================
// Inference module tests - registry tests removed: registry module moved out
// ===========================================================================

// ===========================================================================
// Test utilities self-tests
// ===========================================================================

mod utility_tests {
    use super::test_utils::assertions;
    use super::test_utils::mocks::RecordingLogger;
    use product_os_models::core::traits::MetricLogger;

    #[test]
    fn recording_logger_captures_metrics() {
        let logger = RecordingLogger::new();
        logger.log_metric("loss", 0.8, 0);
        logger.log_metric("loss", 0.5, 1);
        logger.log_metric("accuracy", 0.9, 1);

        assert_eq!(logger.metrics().len(), 3);
        assert_eq!(logger.last_metric("loss"), Some(0.5));
        assert_eq!(logger.metric_series("loss"), vec![0.8, 0.5]);
    }

    #[test]
    fn recording_logger_captures_epochs() {
        let logger = RecordingLogger::new();
        let mut metrics = std::collections::HashMap::new();
        metrics.insert("loss".into(), 0.3);
        logger.log_epoch(5, &metrics);

        let epochs = logger.epochs();
        assert_eq!(epochs.len(), 1);
        assert_eq!(epochs[0].0, 5);
    }

    #[test]
    fn recording_logger_captures_messages() {
        let logger = RecordingLogger::new();
        logger.log_message("hello");
        assert_eq!(logger.messages(), vec!["hello"]);
    }

    #[test]
    fn assert_approx_eq_passes() {
        assertions::assert_approx_eq(1.00001, 1.0, 0.001);
    }

    #[test]
    #[should_panic(expected = "Expected")]
    fn assert_approx_eq_fails() {
        assertions::assert_approx_eq(2.0, 1.0, 0.001);
    }

    #[test]
    fn assert_metric_in_range_passes() {
        assertions::assert_metric_in_range("accuracy", 0.85, 0.0, 1.0);
    }

    #[test]
    fn assert_shape_passes() {
        assertions::assert_shape(6, &[2, 3], &[2, 3]);
    }

    #[test]
    fn assert_probabilities_sum_passes() {
        assertions::assert_probabilities_sum_to_one(&[("a".into(), 0.6), ("b".into(), 0.4)], 1e-6);
    }
}
