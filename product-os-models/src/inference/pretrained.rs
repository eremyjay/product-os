//! Pre-trained model loading and registry.
//!
//! Provides [`PretrainedRegistry`] for discovering available pre-trained
//! models and [`load_pretrained`] for copying local model files for inference.
//!
//! # Sources
//!
//! Pre-trained models can come from three sources:
//!
//! - **Local paths** -- already on disk
//! - URL and Hugging Face sources remain representable in metadata, but loading
//!   them is disabled by the quantum network policy.
//!
//! # Example
//!
//! ```rust,ignore
//! use product_os_models::inference::pretrained::*;
//!
//! let registry = PretrainedRegistry::default_registry();
//! for model in &registry.models {
//!     println!("{}: {}", model.name, model.description);
//! }
//!
//! let info = &registry.models[0];
//! let local_path = load_pretrained(info, std::path::Path::new("./cache"))?;
//! ```

use std::path::Path;

use crate::core::traits::ArtifactFormat;
use crate::core::types::ModelError;

/// Source from which a pre-trained model can be loaded.
/// Local path, URL, or Hugging Face Hub repository.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum PretrainedSource {
    /// Model is already available at a local filesystem path.
    LocalPath(String),
    /// Legacy URL source. Loading it is disabled by the quantum network policy.
    Url(String),
    /// Legacy Hugging Face source. Loading it is disabled by the quantum network policy.
    HuggingFace {
        /// Repository ID (e.g., `"organization/model-name"`).
        repo: String,
        /// Filename within the repository.
        filename: String,
    },
}

/// Information about a pre-trained model.
/// Id, name, source, format, description, and size.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PretrainedModelInfo {
    /// Unique identifier for this pre-trained model.
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Model kind ID (e.g., `"classical-linear-regression"`, `"dl-mlp"`).
    pub model_kind_id: String,
    /// Where to download / find the model.
    pub source: PretrainedSource,
    /// Format of the model artifact.
    pub format: ArtifactFormat,
    /// Short description of the model.
    pub description: String,
    /// Approximate size in megabytes.
    pub size_mb: f64,
}

/// Registry of known pre-trained models.
/// Holds a list of PretrainedModelInfo for discovery and loading.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PretrainedRegistry {
    /// Available pre-trained models.
    pub models: Vec<PretrainedModelInfo>,
}

impl PretrainedRegistry {
    /// Create an empty registry.
    pub fn new() -> Self {
        Self { models: Vec::new() }
    }

    /// Create a registry with some built-in example models.
    ///
    /// Returns a registry pre-populated with example models.
    /// Production deployments should load models from a config file or database.
    pub fn default_registry() -> Self {
        Self {
            models: vec![
                PretrainedModelInfo {
                    id: "iris-logistic-regression".to_string(),
                    name: "Iris Logistic Regression".to_string(),
                    model_kind_id: "classical-logistic-regression".to_string(),
                    source: PretrainedSource::LocalPath(
                        "./data/pretrained/iris-logreg.json".to_string(),
                    ),
                    format: ArtifactFormat::Json,
                    description: "Logistic regression classifier trained on the Iris dataset"
                        .to_string(),
                    size_mb: 0.01,
                },
                PretrainedModelInfo {
                    id: "iris-mlp".to_string(),
                    name: "Iris MLP Classifier".to_string(),
                    model_kind_id: "dl-mlp".to_string(),
                    source: PretrainedSource::LocalPath(
                        "./data/pretrained/iris-mlp.json".to_string(),
                    ),
                    format: ArtifactFormat::Json,
                    description: "MLP classifier trained on the Iris dataset".to_string(),
                    size_mb: 0.05,
                },
            ],
        }
    }

    /// Add a model to the registry.
    pub fn register(&mut self, model: PretrainedModelInfo) {
        self.models.push(model);
    }

    /// Find a model by its ID.
    pub fn find(&self, id: &str) -> Option<&PretrainedModelInfo> {
        self.models.iter().find(|m| m.id == id)
    }

    /// List all available models.
    pub fn list(&self) -> &[PretrainedModelInfo] {
        &self.models
    }

    /// Save the registry to a JSON file.
    pub fn save(&self, path: &str) -> Result<(), ModelError> {
        if let Some(parent) = Path::new(path).parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }

    /// Load a registry from a JSON file.
    pub fn load_from_file(path: &str) -> Result<Self, ModelError> {
        let data = std::fs::read_to_string(path).map_err(ModelError::Io)?;
        let registry: Self = serde_json::from_str(&data)?;
        Ok(registry)
    }
}

impl Default for PretrainedRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Download or copy a pre-trained model to a local target directory.
///
/// Returns the local filesystem path where the model artifact was placed.
///
/// # Arguments
///
/// - `info` -- Metadata about the pre-trained model.
/// - `target_dir` -- Directory where the model should be stored.
///
/// # Errors
///
/// Returns `ModelError::Io` if file operations fail, or `ModelError::NotSupported`
/// if the source type requires unavailable features (e.g., `remote` for HuggingFace).
pub fn load_pretrained(
    info: &PretrainedModelInfo,
    target_dir: &Path,
) -> Result<String, ModelError> {
    std::fs::create_dir_all(target_dir)?;

    let target_path = target_dir.join(&info.id);
    let target_str = target_path
        .to_str()
        .ok_or_else(|| ModelError::Other("Invalid target path".into()))?
        .to_string();

    match &info.source {
        PretrainedSource::LocalPath(src_path) => {
            if !Path::new(src_path).exists() {
                return Err(ModelError::Io(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("Pre-trained model not found at '{}'", src_path),
                )));
            }
            std::fs::copy(src_path, &target_path)?;
            Ok(target_str)
        }
        PretrainedSource::Url(_) => Err(ModelError::NotSupported(
            "URL-based model downloads are disabled by the quantum network policy. Use a LocalPath source instead."
                .into(),
        )),
        PretrainedSource::HuggingFace { .. } => Err(ModelError::NotSupported(
            "Hugging Face model downloads are disabled by the quantum network policy. Provision the model locally."
                .into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pretrained_registry_new() {
        let registry = PretrainedRegistry::new();
        assert!(registry.models.is_empty());
    }

    #[test]
    fn test_pretrained_registry_default() {
        let registry = PretrainedRegistry::default_registry();
        assert!(!registry.models.is_empty());
    }

    #[test]
    fn test_pretrained_registry_register_and_find() {
        let mut registry = PretrainedRegistry::new();
        registry.register(PretrainedModelInfo {
            id: "test-model".into(),
            name: "Test Model".into(),
            model_kind_id: "classical-linear-regression".into(),
            source: PretrainedSource::LocalPath("/tmp/test".into()),
            format: ArtifactFormat::Json,
            description: "A test model".into(),
            size_mb: 0.01,
        });

        assert_eq!(registry.list().len(), 1);
        assert!(registry.find("test-model").is_some());
        assert!(registry.find("nonexistent").is_none());
    }

    #[test]
    fn test_pretrained_registry_save_load() {
        let mut registry = PretrainedRegistry::new();
        registry.register(PretrainedModelInfo {
            id: "test-save".into(),
            name: "Save Test".into(),
            model_kind_id: "dl-mlp".into(),
            source: PretrainedSource::LocalPath("/tmp/test".into()),
            format: ArtifactFormat::Json,
            description: "Test save/load".into(),
            size_mb: 0.1,
        });

        let dir = std::env::temp_dir().join("ml_tooling_test_pretrained_registry");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("registry.json");

        registry.save(path.to_str().unwrap()).unwrap();
        let loaded = PretrainedRegistry::load_from_file(path.to_str().unwrap()).unwrap();
        assert_eq!(loaded.models.len(), 1);
        assert_eq!(loaded.models[0].id, "test-save");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_pretrained_local_path() {
        let dir = std::env::temp_dir().join("ml_tooling_test_pretrained_local");
        let source_dir = dir.join("source");
        let target_dir = dir.join("target");
        std::fs::create_dir_all(&source_dir).unwrap();

        let source_file = source_dir.join("model.json");
        std::fs::write(&source_file, r#"{"test": true}"#).unwrap();

        let info = PretrainedModelInfo {
            id: "test-local".into(),
            name: "Local Test".into(),
            model_kind_id: "classical-linear-regression".into(),
            source: PretrainedSource::LocalPath(source_file.to_str().unwrap().to_string()),
            format: ArtifactFormat::Json,
            description: "Test".into(),
            size_mb: 0.01,
        };

        let result = load_pretrained(&info, &target_dir).unwrap();
        assert!(Path::new(&result).exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_load_pretrained_missing_file() {
        let target_dir = std::env::temp_dir().join("ml_tooling_test_pretrained_missing");
        let info = PretrainedModelInfo {
            id: "missing".into(),
            name: "Missing".into(),
            model_kind_id: "classical-linear-regression".into(),
            source: PretrainedSource::LocalPath("/nonexistent/path/model.json".into()),
            format: ArtifactFormat::Json,
            description: "Missing".into(),
            size_mb: 0.01,
        };

        let result = load_pretrained(&info, &target_dir);
        assert!(result.is_err());

        let _ = std::fs::remove_dir_all(&target_dir);
    }

    #[test]
    fn test_pretrained_source_serialization() {
        let sources = vec![
            PretrainedSource::LocalPath("/tmp/model".into()),
            PretrainedSource::Url("https://example.com/model.bin".into()),
            PretrainedSource::HuggingFace {
                repo: "org/model".into(),
                filename: "model.bin".into(),
            },
        ];

        for source in sources {
            let json = serde_json::to_string(&source).unwrap();
            let de: PretrainedSource = serde_json::from_str(&json).unwrap();
            match (&source, &de) {
                (PretrainedSource::LocalPath(a), PretrainedSource::LocalPath(b)) => {
                    assert_eq!(a, b)
                }
                (PretrainedSource::Url(a), PretrainedSource::Url(b)) => assert_eq!(a, b),
                (
                    PretrainedSource::HuggingFace { repo: r1, .. },
                    PretrainedSource::HuggingFace { repo: r2, .. },
                ) => assert_eq!(r1, r2),
                _ => panic!("Source variant mismatch"),
            }
        }
    }
}
