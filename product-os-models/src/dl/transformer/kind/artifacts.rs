//! Artifact serialization and deserialization for Transformer models.

use crate::core::types::ModelError;

use super::TransformerVariant;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct TransformerArtifact {
    pub(crate) variant: TransformerVariant,
    pub(crate) n_classes: usize,
    pub(crate) d_model: usize,
}

pub(super) fn save_transformer_artifact(
    path: &str,
    variant: &TransformerVariant,
    n_classes: usize,
    d_model: usize,
) -> Result<(), ModelError> {
    if let Some(parent) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(parent)?;
    }
    let artifact = TransformerArtifact {
        variant: variant.clone(),
        n_classes,
        d_model,
    };
    let data = serde_json::to_string_pretty(&artifact)?;
    std::fs::write(path, data)?;
    Ok(())
}

pub(super) fn load_transformer_artifact(
    path: &str,
) -> Result<(TransformerVariant, TransformerArtifact), ModelError> {
    let data = std::fs::read_to_string(path).map_err(ModelError::Io)?;
    let artifact: TransformerArtifact = serde_json::from_str(&data)?;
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
