//! Piper embedded setup: download default voice .onnx + .onnx.json so piper_embedded works with no subprocess or system libs.

use crate::error::VoiceError;
use std::path::{Path, PathBuf};
use std::process::Stdio;

#[cfg(feature = "piper_embedded")]
const VOICE_NAME: &str = "en_US-lessac-medium";
#[cfg(feature = "piper_embedded")]
const BASE_URL: &str =
    "https://huggingface.co/rhasspy/piper-voices/resolve/main/en/en_US/lessac/medium";

/// Ensures the default Piper embedded voice (config JSON + ONNX) is present. Downloads if missing.
/// Returns the path to the config JSON (e.g. `.piper-voices/en_US-lessac-medium.onnx.json`).
#[cfg(feature = "piper_embedded")]
#[allow(dead_code)]
pub fn ensure_piper_embedded_ready(base_dir: Option<PathBuf>) -> Result<PathBuf, VoiceError> {
    let base = base_dir.unwrap_or_else(crate::config::voice_data_dir);
    std::fs::create_dir_all(&base)
        .map_err(|e| VoiceError::BackendError(format!("create dir {:?}: {}", base, e)))?;

    let config_path = base.join(format!("{}.onnx.json", VOICE_NAME));
    let onnx_path = base.join(format!("{}.onnx", VOICE_NAME));

    if !config_path.exists() {
        eprintln!("[piper_embedded] Downloading voice config (.onnx.json); progress below:");
        download_file(
            &format!("{}/{}.onnx.json", BASE_URL, VOICE_NAME),
            &config_path,
        )?;
    }
    if !onnx_path.exists() {
        eprintln!("[piper_embedded] Downloading voice model (.onnx, ~45 MB); progress below:");
        download_file(&format!("{}/{}.onnx", BASE_URL, VOICE_NAME), &onnx_path)?;
    }

    if !config_path.is_file() {
        return Err(VoiceError::BackendError(format!(
            "Piper embedded config missing at {:?}",
            config_path
        )));
    }
    Ok(config_path)
}

#[cfg(not(feature = "piper_embedded"))]
#[allow(dead_code)]
pub fn ensure_piper_embedded_ready(_base_dir: Option<PathBuf>) -> Result<PathBuf, VoiceError> {
    Err(VoiceError::BackendError(
        "piper_embedded feature not enabled".into(),
    ))
}

#[cfg(feature = "piper_embedded")]
fn download_file(url: &str, dest: &Path) -> Result<(), VoiceError> {
    let parent = dest
        .parent()
        .ok_or_else(|| VoiceError::BackendError("no parent for dest".into()))?;
    let name = dest.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let status = std::process::Command::new("curl")
        .args(["-L", "--progress-bar", "-o", name, url])
        .current_dir(parent)
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .status()
        .map_err(|e| VoiceError::BackendError(format!("curl failed: {}", e)))?;
    if !status.success() {
        return Err(VoiceError::BackendError(format!(
            "curl download failed for {}",
            url
        )));
    }
    Ok(())
}
