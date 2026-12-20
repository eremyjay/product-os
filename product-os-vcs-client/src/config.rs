use serde::{Deserialize, Serialize};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Git,
    Patchwork,
    Dual,
}

/// Repository configuration. Executable paths and credentials are deliberately
/// excluded from repository-controlled settings.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ClientConfig {
    pub schema_version: u32,
    pub mode: Mode,
    pub authority: Option<String>,
    pub git: Option<GitConfig>,
    pub patchwork: Option<PatchworkConfig>,
    pub dual: Option<DualConfig>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GitConfig {
    pub remote: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PatchworkConfig {
    pub peer: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DualConfig {
    pub local_sync: Option<String>,
    pub publish: Option<String>,
    pub remote_failure: Option<String>,
    pub unsupported: Option<String>,
}

impl ClientConfig {
    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Self = toml::from_str(text).map_err(|error| error.to_string())?;
        if config.schema_version != 1 {
            return Err(format!(
                "unsupported client configuration version {}",
                config.schema_version
            ));
        }
        if config.mode == Mode::Dual && config.authority.as_deref().is_some_and(|a| a != "git") {
            return Err("dual mode currently requires Git authority".into());
        }
        if let Some(dual) = &config.dual {
            for (name, value, allowed) in [
                ("local_sync", &dual.local_sync, &["required"][..]),
                (
                    "publish",
                    &dual.publish,
                    &["both", "git", "patchwork", "disabled"][..],
                ),
                ("remote_failure", &dual.remote_failure, &["require_all"][..]),
                ("unsupported", &dual.unsupported, &["error"][..]),
            ] {
                if value
                    .as_deref()
                    .is_some_and(|value| !allowed.contains(&value))
                {
                    return Err(format!("unsupported dual.{name} value"));
                }
            }
        }
        Ok(config)
    }

    pub(crate) fn for_mode(mode: Mode) -> Self {
        Self {
            schema_version: 1,
            mode,
            authority: (mode == Mode::Dual).then(|| "git".into()),
            git: None,
            patchwork: None,
            dual: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UserConfig {
    schema_version: u32,
    #[serde(default)]
    directories: Vec<DirectoryRule>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DirectoryRule {
    path: PathBuf,
    client: ClientConfig,
}

/// User-owned configuration takes precedence over repository configuration.
pub(crate) fn user_override(directory: &Path) -> Result<Option<(ClientConfig, PathBuf)>, String> {
    let explicit = env::var_os("PRODUCT_OS_VCS_CONFIG").map(PathBuf::from);
    let path = explicit.clone().or_else(|| {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                env::var_os("HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .map(|p| p.join(".config"))
            })
            .map(|p| p.join("product-os/vcs-client.toml"))
    });
    let Some(path) = path else {
        return Ok(None);
    };
    if !path.is_absolute() {
        return Err("PRODUCT_OS_VCS_CONFIG must be an absolute path".into());
    }
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound && explicit.is_none() => {
            return Ok(None)
        }
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    let config: UserConfig =
        toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    if config.schema_version != 1 {
        return Err("unsupported user configuration version".into());
    }
    let mut selected: Option<(usize, ClientConfig)> = None;
    for rule in config.directories {
        if !rule.path.is_absolute() {
            return Err("user directory rules require absolute paths".into());
        }
        let root = rule
            .path
            .canonicalize()
            .map_err(|e| format!("{}: {e}", rule.path.display()))?;
        if !root.is_dir() {
            return Err("user directory rule must identify a directory".into());
        }
        // Reuse the same validation as repository configuration.
        let validated =
            ClientConfig::parse(&toml::to_string(&rule.client).map_err(|e| e.to_string())?)?;
        if directory.starts_with(&root) {
            let depth = root.components().count();
            if selected.as_ref().is_some_and(|(n, _)| *n == depth) {
                return Err(format!(
                    "ambiguous user directory rule for {}",
                    root.display()
                ));
            }
            if selected.as_ref().is_none_or(|(n, _)| depth > *n) {
                selected = Some((depth, validated));
            }
        }
    }
    Ok(selected.map(|(_, config)| (config, path)))
}

pub(crate) fn mode_override() -> Result<Option<Mode>, String> {
    let Some(value) = env::var_os("PRODUCT_OS_VCS_MODE") else {
        return Ok(None);
    };
    match value.to_str() {
        Some("git") => Ok(Some(Mode::Git)),
        Some("patchwork") => Ok(Some(Mode::Patchwork)),
        Some("dual") => Ok(Some(Mode::Dual)),
        _ => Err("PRODUCT_OS_VCS_MODE must be git, patchwork or dual".into()),
    }
}
