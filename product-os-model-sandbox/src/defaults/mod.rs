use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::acl::loader::load_file;
use crate::config::SandboxConfig;
use crate::error::{Result, SandboxError};

const PROFILE_EXTENSIONS: &[&str] = &["toml", "yaml", "yml", "json"];

#[derive(Debug, Default)]
pub struct GlobalDefaults {
    pub profiles: HashMap<String, SandboxConfig>,
    pub active_profile: Option<String>,
}

pub fn discover_profiles_dir() -> Option<PathBuf> {
    let xdg_dir = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .ok()
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|home| PathBuf::from(home).join(".config"))
        })?;

    let path = xdg_dir.join("product-os-model-sandbox").join("profiles");
    path.is_dir().then_some(path)
}

pub fn load_profiles(dir: &Path) -> Result<HashMap<String, SandboxConfig>> {
    let mut profiles = HashMap::new();
    let entries = std::fs::read_dir(dir).map_err(SandboxError::Io)?;
    for entry in entries {
        let entry = entry.map_err(SandboxError::Io)?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if !PROFILE_EXTENSIONS.contains(&ext) {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if stem.is_empty() || stem == "default" {
            continue;
        }
        let config: SandboxConfig = load_file(&path)?;
        profiles.insert(stem, config);
    }
    Ok(profiles)
}

pub fn load_default_profile(dir: &Path) -> Result<Option<SandboxConfig>> {
    for name in [
        "default.toml",
        "default.yaml",
        "default.yml",
        "default.json",
    ] {
        let path = dir.join(name);
        if path.is_file() {
            let config: SandboxConfig = load_file(&path)?;
            return Ok(Some(config));
        }
    }
    Ok(None)
}

pub fn compose_profiles(
    base: SandboxConfig,
    profile_names: &[String],
    profiles: &HashMap<String, SandboxConfig>,
) -> Result<SandboxConfig> {
    let mut result = base;
    for name in profile_names {
        let profile = profiles.get(name).ok_or_else(|| {
            SandboxError::ConfigValidation(format!(
                "sandbox.inherit references unknown profile '{name}'"
            ))
        })?;
        result = result.clone().merge(profile.clone());
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{PermissionsConfig, PolicyConfig};

    #[test]
    fn load_profiles_skips_default_profile() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("default.toml"),
            "[policy]\ndefault = \"deny\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("python.toml"),
            "[permissions]\nnetwork = false\n",
        )
        .unwrap();

        let profiles = load_profiles(dir.path()).unwrap();
        assert!(!profiles.contains_key("default"));
        assert!(profiles.contains_key("python"));
    }

    #[test]
    fn compose_profiles_errors_on_missing_profile() {
        let err = compose_profiles(
            SandboxConfig::default(),
            &["missing".into()],
            &HashMap::new(),
        )
        .unwrap_err();
        assert!(matches!(err, SandboxError::ConfigValidation(_)));
    }

    #[test]
    fn compose_profiles_applies_in_declared_order() {
        let mut profiles = HashMap::new();
        profiles.insert(
            "base".into(),
            SandboxConfig {
                policy: Some(PolicyConfig {
                    default: Some("allow".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );
        profiles.insert(
            "tighten".into(),
            SandboxConfig {
                permissions: Some(PermissionsConfig {
                    network: Some(false),
                    ..Default::default()
                }),
                ..Default::default()
            },
        );

        let config = compose_profiles(
            SandboxConfig::default(),
            &["base".into(), "tighten".into()],
            &profiles,
        )
        .unwrap();

        assert_eq!(
            config.policy.as_ref().and_then(|p| p.default.as_deref()),
            Some("allow")
        );
        assert_eq!(
            config.permissions.as_ref().and_then(|p| p.network),
            Some(false)
        );
    }
}
