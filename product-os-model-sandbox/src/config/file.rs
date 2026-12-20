use std::path::{Path, PathBuf};

use crate::acl::loader::ConfigFormat;
use crate::error::{Result, SandboxError};

use super::SandboxConfig;

/// Parse a TOML string into a `SandboxConfig`.
pub fn from_str(s: &str) -> Result<SandboxConfig> {
    let cfg: SandboxConfig = toml::from_str(s)?;
    Ok(cfg)
}

/// Parse a config string in the given format into a `SandboxConfig`.
pub fn from_str_format(s: &str, format: ConfigFormat) -> Result<SandboxConfig> {
    format.deserialize(s)
}

/// Read and parse a config file at `path`, detecting format from the file extension.
/// Falls back to TOML if the extension is unrecognized.
pub fn from_file(path: &Path) -> Result<SandboxConfig> {
    if !path.exists() {
        return Err(SandboxError::ConfigNotFound(path.to_path_buf()));
    }
    let contents = std::fs::read_to_string(path)?;

    let format = path
        .extension()
        .and_then(|ext| ext.to_str())
        .and_then(ConfigFormat::from_extension)
        .unwrap_or(ConfigFormat::Toml);

    format.deserialize(&contents)
}

fn try_local_names(base: &str, extensions: &[&str]) -> Option<PathBuf> {
    for ext in extensions {
        let local = PathBuf::from(format!("{base}.{ext}"));
        if local.exists() {
            return Some(local);
        }
    }
    None
}

fn try_xdg_dir(xdg_dir: &Path, config_dir_name: &str, extensions: &[&str]) -> Option<PathBuf> {
    for ext in extensions {
        let global = xdg_dir.join(config_dir_name).join(format!("config.{ext}"));
        if global.exists() {
            return Some(global);
        }
    }
    None
}

/// Search standard locations for a config file, returning the first one found:
///
/// 1. `./product-os-model-sandbox.{toml,yaml,yml,json}`
/// 2. `./product-os-cli-sandbox.{toml,yaml,yml,json}` (legacy compatibility)
/// 3. `$XDG_CONFIG_HOME/product-os-model-sandbox/config.{toml,yaml,yml,json}`
/// 4. `$XDG_CONFIG_HOME/product-os-cli-sandbox/config.{...}` (legacy compatibility)
///
/// Returns `None` if no config file exists.
pub fn discover_config() -> Option<PathBuf> {
    let extensions = ["toml", "yaml", "yml", "json"];

    if let Some(p) = try_local_names("product-os-model-sandbox", &extensions) {
        return Some(p);
    }
    if let Some(p) = try_local_names("product-os-cli-sandbox", &extensions) {
        return Some(p);
    }

    let xdg_dir = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .ok()
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|h| PathBuf::from(h).join(".config"))
        })?;

    if let Some(p) = try_xdg_dir(&xdg_dir, "product-os-model-sandbox", &extensions) {
        return Some(p);
    }
    try_xdg_dir(&xdg_dir, "product-os-cli-sandbox", &extensions)
}
