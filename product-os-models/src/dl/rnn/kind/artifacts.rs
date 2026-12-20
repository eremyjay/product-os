//! RNN artifact serialization and deserialization.

use super::RnnVariant;
use crate::core::types::ModelError;

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct RnnArtifact {
    pub(crate) variant: RnnVariant,
    pub(crate) n_classes: usize,
    pub(crate) hidden_dim: usize,
    pub(crate) n_layers: usize,
    pub(crate) bidirectional: bool,
}

pub(super) fn save_rnn_artifact(
    path: &str,
    variant: &RnnVariant,
    n_classes: usize,
    hidden_dim: usize,
    n_layers: usize,
    bidirectional: bool,
) -> Result<(), ModelError> {
    if let Some(parent) = std::path::Path::new(path).parent() {
        std::fs::create_dir_all(parent)?;
    }
    let artifact = RnnArtifact {
        variant: variant.clone(),
        n_classes,
        hidden_dim,
        n_layers,
        bidirectional,
    };
    let data = serde_json::to_string_pretty(&artifact)?;
    std::fs::write(path, data)?;
    Ok(())
}

pub(super) fn load_rnn_artifact(path: &str) -> Result<(RnnVariant, RnnArtifact), ModelError> {
    let data = std::fs::read_to_string(path).map_err(ModelError::Io)?;
    let artifact: RnnArtifact = serde_json::from_str(&data)?;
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
