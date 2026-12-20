//! Feature Flag Combination Matrix Tests.
//!
//! These tests verify that individual feature flags and common combinations
//! compile correctly. Each test is gated behind its corresponding feature(s).
//!
//! The CI matrix (`feature-matrix` job) tests compilation with each feature
//! combination. These runtime tests verify that registered types and
//! functions are available when expected.

// ===========================================================================
// Individual features: verify public API surface is available
// ===========================================================================

#[test]
fn core_types_always_available() {
    // Core types are always compiled (no feature gate)
    let tensor = product_os_models::core::types::ModelTensor::Dense {
        shape: vec![1],
        data: vec![1.0],
    };
    assert!(matches!(
        tensor,
        product_os_models::core::types::ModelTensor::Dense { .. }
    ));
    let err = product_os_models::core::types::ModelError::Other("test".into());
    assert!(matches!(
        err,
        product_os_models::core::types::ModelError::Other(_)
    ));
    let input = product_os_models::core::types::ModelInput::Tabular(vec![1.0]);
    assert!(matches!(
        input,
        product_os_models::core::types::ModelInput::Tabular(_)
    ));
    let output = product_os_models::core::types::ModelOutput::Regression(1.0);
    assert!(matches!(
        output,
        product_os_models::core::types::ModelOutput::Regression(_)
    ));
}

#[test]
fn core_traits_always_available() {
    let cat = product_os_models::core::traits::ModelCategory::Classical;
    assert!(matches!(
        cat,
        product_os_models::core::traits::ModelCategory::Classical
    ));
    let caps = product_os_models::core::traits::ModelCapabilities::default();
    assert!(!caps.trainable);
    let fmt = product_os_models::core::traits::ArtifactFormat::Json;
    assert!(matches!(
        fmt,
        product_os_models::core::traits::ArtifactFormat::Json
    ));
}

#[cfg(feature = "data")]
#[test]
fn data_module_available() {
    let samples = product_os_models::data::samples::available_samples();
    assert!(!samples.is_empty());
    assert!(samples.contains(&"iris"));
    let source = product_os_models::data::dataset::DataSource::InMemory;
    assert!(matches!(
        source,
        product_os_models::data::dataset::DataSource::InMemory
    ));
}

#[cfg(feature = "preprocessing")]
#[test]
fn preprocessing_module_available() {
    use product_os_models::preprocessing::transform::Transform;
    let scaler = product_os_models::preprocessing::StandardScaler::new();
    assert_eq!(scaler.name(), "StandardScaler");
    let pipeline = product_os_models::preprocessing::Pipeline::new("test");
    assert_eq!(pipeline.name, "test");
}

#[cfg(feature = "classical")]
#[test]
fn classical_module_available() {
    let kinds = product_os_models::classical::register_classical_kinds();
    assert!(kinds.len() > 0);
}

#[cfg(feature = "dl-core")]
#[test]
fn dl_core_module_available() {
    use product_os_models::ModelKind;
    let kinds = product_os_models::dl::register_dl_kinds();
    assert!(kinds.iter().all(|k| !k.id().is_empty()) || kinds.is_empty());
}

#[cfg(feature = "dl-mlp")]
#[test]
fn dl_mlp_module_available() {
    use product_os_models::ModelKind;
    let kind = product_os_models::dl::mlp::kind::MlpKind::new();
    assert_eq!(kind.id(), "dl-mlp");
}

#[cfg(feature = "experiments")]
#[test]
fn experiments_module_available() {
    use product_os_models::experiments::store::ExperimentStoreExt;
    let store = product_os_models::experiments::memory_store::InMemoryExperimentStore::new();
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(store.list_experiments());
    assert!(result.is_ok());
}

#[cfg(feature = "tuning")]
#[test]
fn tuning_module_available() {
    let space = product_os_models::tuning::search_space::SearchSpace { dimensions: vec![] };
    assert!(space.dimensions.is_empty());
}

#[cfg(feature = "custom-graph")]
#[test]
fn custom_graph_module_available() {
    let result = product_os_models::custom::expression::parser::parse_expression("x + 1");
    assert!(result.is_ok());
}

// inference_module_available and onnx_module_available removed: registry module moved out
// interpretability_module_compiles removed: interpretability module moved out
// eda_module_available removed: eda module moved out

// ===========================================================================
// Common combinations: verify no compilation conflicts
// ===========================================================================

#[cfg(all(feature = "classical", feature = "data"))]
#[test]
fn classical_plus_data_no_conflict() {
    let kinds = product_os_models::classical::register_classical_kinds();
    assert!(kinds.len() > 0);
    let samples = product_os_models::data::samples::available_samples();
    assert!(!samples.is_empty());
}

#[cfg(all(feature = "dl-mlp", feature = "experiments"))]
#[test]
fn dl_plus_experiments_no_conflict() {
    use product_os_models::experiments::store::ExperimentStoreExt;
    use product_os_models::ModelKind;
    let kind = product_os_models::dl::mlp::kind::MlpKind::new();
    assert_eq!(kind.id(), "dl-mlp");
    let store = product_os_models::experiments::memory_store::InMemoryExperimentStore::new();
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(store.list_experiments());
    assert!(result.is_ok());
}

// classical_inference_onnx_no_conflict removed: registry module moved out

#[cfg(feature = "ml-full")]
#[test]
fn ml_full_bundle_all_modules_available() {
    use product_os_models::experiments::store::ExperimentStoreExt;
    use product_os_models::preprocessing::transform::Transform;
    let kinds = product_os_models::classical::register_classical_kinds();
    assert!(kinds.len() > 0);
    let dl_kinds = product_os_models::dl::register_dl_kinds();
    assert!(dl_kinds.len() > 0);
    let samples = product_os_models::data::samples::available_samples();
    assert!(!samples.is_empty());
    let scaler = product_os_models::preprocessing::StandardScaler::new();
    assert_eq!(scaler.name(), "StandardScaler");
    let store = product_os_models::experiments::memory_store::InMemoryExperimentStore::new();
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(store.list_experiments());
    assert!(result.is_ok());
    let parse_result = product_os_models::custom::expression::parser::parse_expression("x");
    assert!(parse_result.is_ok());
}

#[cfg(feature = "all")]
#[test]
fn all_bundle_compiles_and_runs() {
    use product_os_models::experiments::store::ExperimentStoreExt;
    use product_os_models::preprocessing::transform::Transform;
    let kinds = product_os_models::classical::register_classical_kinds();
    assert!(kinds.len() > 0);
    let dl_kinds = product_os_models::dl::register_dl_kinds();
    assert!(dl_kinds.len() > 0);
    let samples = product_os_models::data::samples::available_samples();
    assert!(!samples.is_empty());
    let scaler = product_os_models::preprocessing::StandardScaler::new();
    assert_eq!(scaler.name(), "StandardScaler");
    let store = product_os_models::experiments::memory_store::InMemoryExperimentStore::new();
    let result = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(store.list_experiments());
    assert!(result.is_ok());
}
