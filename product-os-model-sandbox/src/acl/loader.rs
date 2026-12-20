use std::path::{Path, PathBuf};

use serde::{Serialize, de::DeserializeOwned};

use crate::error::{Result, SandboxError};

const EXTENSIONS: &[&str] = &["toml", "yaml", "yml", "json"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigFormat {
    Toml,
    Yaml,
    Json,
}

impl ConfigFormat {
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_lowercase().as_str() {
            "toml" => Some(ConfigFormat::Toml),
            "yaml" | "yml" => Some(ConfigFormat::Yaml),
            "json" => Some(ConfigFormat::Json),
            _ => None,
        }
    }

    pub fn deserialize<T: DeserializeOwned>(&self, contents: &str) -> Result<T> {
        match self {
            ConfigFormat::Toml => {
                toml::from_str(contents).map_err(|e| SandboxError::ConfigParse(e.to_string()))
            }
            ConfigFormat::Yaml => {
                serde_yaml::from_str(contents).map_err(|e| SandboxError::ConfigParse(e.to_string()))
            }
            ConfigFormat::Json => {
                serde_json::from_str(contents).map_err(|e| SandboxError::ConfigParse(e.to_string()))
            }
        }
    }

    pub fn serialize<T: Serialize>(&self, value: &T) -> Result<String> {
        match self {
            ConfigFormat::Toml => toml::to_string_pretty(value)
                .map_err(|e| SandboxError::ConfigValidation(e.to_string())),
            ConfigFormat::Yaml => serde_yaml::to_string(value)
                .map_err(|e| SandboxError::ConfigValidation(e.to_string())),
            ConfigFormat::Json => serde_json::to_string_pretty(value)
                .map_err(|e| SandboxError::ConfigValidation(e.to_string())),
        }
    }

    pub fn extension(&self) -> &'static str {
        match self {
            ConfigFormat::Toml => "toml",
            ConfigFormat::Yaml => "yaml",
            ConfigFormat::Json => "json",
        }
    }
}

pub fn load_file<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let contents = std::fs::read_to_string(path)?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let format = ConfigFormat::from_extension(ext).ok_or_else(|| {
        SandboxError::ConfigValidation(format!("unsupported config format: {ext}"))
    })?;
    format.deserialize(&contents)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AclKind {
    Allow,
    Deny,
}

impl AclKind {
    fn as_str(&self) -> &'static str {
        match self {
            AclKind::Allow => "allow",
            AclKind::Deny => "deny",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AclDimension {
    Commands,
    Filesystem,
    Network,
    Environment,
    Signals,
    Syscalls,
    Users,
    Devices,
    IpcServices,
    Dns,
    FileExtensions,
    Runtimes,
    Clipboard,
}

impl AclDimension {
    pub fn file_stem(&self) -> &'static str {
        match self {
            AclDimension::Commands => "commands",
            AclDimension::Filesystem => "filesystem",
            AclDimension::Network => "network",
            AclDimension::Environment => "environment",
            AclDimension::Signals => "signals",
            AclDimension::Syscalls => "syscalls",
            AclDimension::Users => "users",
            AclDimension::Devices => "devices",
            AclDimension::IpcServices => "ipc-services",
            AclDimension::Dns => "dns",
            AclDimension::FileExtensions => "file-extensions",
            AclDimension::Runtimes => "runtimes",
            AclDimension::Clipboard => "clipboard",
        }
    }
}

pub fn discover_acl_file(dir: &Path, dimension: AclDimension, kind: AclKind) -> Option<PathBuf> {
    let stem = dimension.file_stem();
    let kind_str = kind.as_str();

    for ext in EXTENSIONS {
        let name = format!("{stem}.{kind_str}.{ext}");
        let path = dir.join(&name);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

pub fn load_acl_files<T: DeserializeOwned>(
    directories: &[PathBuf],
    dimension: AclDimension,
    kind: AclKind,
) -> Result<Vec<T>> {
    let mut configs = Vec::new();
    for dir in directories {
        if let Some(path) = discover_acl_file(dir, dimension, kind) {
            let config = load_file(&path)?;
            configs.push(config);
        }
    }
    Ok(configs)
}
