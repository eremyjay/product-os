//! CNN artifact serialization and deserialization.

use super::super::image_batcher::{ImageDataConfig, ImageDataset};
use super::CnnVariant;
use crate::core::types::ModelError;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct CnnArtifact {
    pub(crate) variant: CnnVariant,
    pub(crate) image_config: ImageDataConfig,
    pub(crate) class_labels: Vec<String>,
    pub(crate) n_classes: usize,
}

pub(super) fn save_cnn_artifact(
    path: &str,
    variant: &CnnVariant,
    dataset: &ImageDataset,
) -> Result<(), ModelError> {
    if let Some(parent) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(parent)?;
    }
    let artifact = CnnArtifact {
        variant: variant.clone(),
        image_config: dataset.config.clone(),
        class_labels: dataset.classes.clone(),
        n_classes: dataset.n_classes(),
    };
    let data = serde_json::to_string_pretty(&artifact)?;
    std::fs::write(path, data)?;
    Ok(())
}

pub(super) fn load_cnn_artifact(path: &str) -> Result<(CnnVariant, CnnArtifact), ModelError> {
    let data = std::fs::read_to_string(path).map_err(ModelError::Io)?;
    let artifact: CnnArtifact = serde_json::from_str(&data)?;
    Ok((artifact.variant.clone(), artifact))
}

pub(super) fn chrono_lite_timestamp() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    format!("{}", ts)
}
