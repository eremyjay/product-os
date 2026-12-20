//! Config load from code-fixer.toml / .code-fixer.toml, env CODE_FIXER_*, and defaults.

use crate::finding::Severity;
use serde::Deserialize;
use std::env;
use std::path::{Path, PathBuf};
use std::fs;

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "kebab-case", default)]
pub struct ConfigFile {
    pub path: Option<PathBuf>,
    pub mode: Option<String>,
    pub exclude: Option<Vec<String>>,
    pub output: Option<OutputSection>,
    pub stub: Option<StubSection>,
    pub sandbox: Option<SandboxSection>,
    pub checkers: Option<CheckerSection>,
    pub baseline_path: Option<PathBuf>,
    pub llm: Option<LlmSection>,
    pub cache_dir: Option<PathBuf>,
}

/// LLM checker config: provider, model, base URL (ollama/vllm), API key env var name.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[allow(dead_code)] // deserialized; runtime uses LlmConfig
pub struct LlmSection {
    pub provider: String,
    pub model: String,
    pub base_url: Option<String>,
    /// Env var name for API key (e.g. OPENAI_API_KEY). Not used for ollama.
    pub api_key_env: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "kebab-case", default)]
pub struct CheckerSection {
    pub parallel: Option<bool>,
    /// If set, only these checkers run (e.g. ["stub", "clippy"]). Otherwise all enabled-by-feature run.
    pub enable: Option<Vec<String>>,
    pub scripts: Option<Vec<ScriptEntry>>,
    pub custom_tools: Option<Vec<CustomToolEntry>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[allow(dead_code)] // deserialized for future script/custom checkers
pub struct ScriptEntry {
    pub path: String,
    pub args: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[allow(dead_code)]
pub struct CustomToolEntry {
    pub command: String,
    pub args: Option<Vec<String>>,
    pub output_parser: Option<String>,
    pub pattern: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "kebab-case", default)]
pub struct SandboxSection {
    pub enabled: Option<bool>,
    pub config_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "kebab-case", default)]
pub struct OutputSection {
    pub format: Option<String>,
    pub fail_on: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "kebab-case", default)]
pub struct StubSection {
    pub severity: Option<String>,
    pub scan_comments: Option<bool>,
}

/// Runtime config merged from file, env, and CLI.
#[derive(Debug, Clone)]
pub struct Config {
    /// Crate/workspace root path (after resolution).
    pub path: PathBuf,
    /// Paths/globs to exclude from scanning (e.g. target/, out/).
    pub exclude: Vec<String>,
    /// Severity for stub findings.
    pub stub_severity: Severity,
    /// Whether to scan // TODO, // FIXME, // STUB comments.
    pub stub_scan_comments: bool,
    /// Use sandbox for subprocess execution (when sandbox feature enabled). Overridden by --no-sandbox.
    pub sandbox_enabled: bool,
    /// Optional path to sandbox config file (product-os-cli-sandbox format).
    pub sandbox_config_file: Option<PathBuf>,
    /// Run read-only checkers in parallel when true.
    pub parallel: bool,
    /// If set, only these checker names run; otherwise all enabled (by feature) run.
    pub checkers_enable: Option<Vec<String>>,
    /// Path to baseline file (e.g. code-fixer.baseline.json). If present, only findings not in baseline fail.
    pub baseline_path: Option<PathBuf>,
    /// Script entries from config (for scripts checker).
    pub scripts: Vec<ScriptEntry>,
    /// Custom tool entries from config (for custom_tools checker).
    pub custom_tools: Vec<CustomToolEntry>,
    /// LLM checker config (provider, model, base_url, api_key_env). Only used when feature "llm" and checkers enable "llm".
    pub llm: Option<LlmConfig>,
    /// Cache directory for checker outputs (None = use default).
    pub cache_dir: Option<PathBuf>,
}

/// Runtime LLM config (from [llm] section).
#[derive(Debug, Clone)]
#[allow(dead_code)] // used when feature "llm" checker is enabled
pub struct LlmConfig {
    pub provider: String,
    pub model: String,
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            path: PathBuf::from("."),
            exclude: vec!["target/".to_string(), "out/".to_string()],
            stub_severity: Severity::Warning,
            stub_scan_comments: true,
            sandbox_enabled: true,
            sandbox_config_file: None,
            parallel: false,
            checkers_enable: None,
            baseline_path: None,
            scripts: Vec::new(),
            custom_tools: Vec::new(),
            llm: None,
            cache_dir: None,
        }
    }
}

fn parse_severity(s: &str) -> Severity {
    match s.to_lowercase().as_str() {
        "error" => Severity::Error,
        "warning" => Severity::Warning,
        "info" => Severity::Info,
        _ => Severity::Warning,
    }
}

/// CLI args passed into config loading (avoids circular dependency on main).
#[allow(dead_code)] // fields read in main, not in Config::load
pub struct CliConfigInput {
    pub path: PathBuf,
    pub config: Option<PathBuf>,
    pub no_sandbox: bool,
    pub update_baseline: bool,
    pub changed_since: Option<String>,
}

impl Config {
    /// Load config: path and optional config path, then file, then env CODE_FIXER_*, then defaults.
    pub fn load(cli: &CliConfigInput) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let mut path = cli.path.clone();
        if path.is_relative() {
            path = env::current_dir()?.join(path);
        }
        path = fs::canonicalize(&path).map_err(|e| {
            format!("invalid path {:?}: {}", path, e)
        })?;

        let mut exclude = Self::default().exclude;
        let mut stub_severity = Self::default().stub_severity;
        let mut stub_scan_comments = Self::default().stub_scan_comments;
        let mut sandbox_enabled = Self::default().sandbox_enabled;
        let mut sandbox_config_file = Self::default().sandbox_config_file;
        let mut parallel = Self::default().parallel;
        let mut checkers_enable = Self::default().checkers_enable;
        let mut baseline_path = Self::default().baseline_path;
        let mut scripts = Self::default().scripts;
        let mut custom_tools = Self::default().custom_tools;
        let mut llm = Self::default().llm;
        let mut cache_dir = Self::default().cache_dir;

        // Config file: --config, or ./code-fixer.toml, or ./.code-fixer.toml
        let config_path = cli.config.clone().or_else(|| {
            let current = path.clone();
            ["code-fixer.toml", ".code-fixer.toml"]
                .iter()
                .map(|name| current.join(name))
                .find(|p| p.is_file())
        });

        if let Some(ref config_path) = config_path {
            if config_path.is_file() {
                let content = fs::read_to_string(config_path)
                    .map_err(|e| format!("reading config {:?}: {}", config_path, e))?;
                let file: ConfigFile = toml::from_str(&content)
                    .map_err(|e| format!("parsing config: {}", e))?;
                if let Some(ex) = file.exclude {
                    exclude = ex;
                }
                if let Some(ref stub) = file.stub {
                    if let Some(ref s) = stub.severity {
                        stub_severity = parse_severity(s);
                    }
                    if let Some(b) = stub.scan_comments {
                        stub_scan_comments = b;
                    }
                }
                if let Some(ref sandbox) = file.sandbox {
                    if let Some(b) = sandbox.enabled {
                        sandbox_enabled = b;
                    }
                    if let Some(ref p) = sandbox.config_file {
                        sandbox_config_file = Some(p.clone());
                    }
                }
                if let Some(ref checkers) = file.checkers {
                    if let Some(b) = checkers.parallel {
                        parallel = b;
                    }
                    if let Some(ref list) = checkers.enable {
                        checkers_enable = Some(list.clone());
                    }
                    if let Some(ref s) = checkers.scripts {
                        scripts = s.clone();
                    }
                    if let Some(ref ct) = checkers.custom_tools {
                        custom_tools = ct.clone();
                    }
                }
                if let Some(ref bp) = file.baseline_path {
                    baseline_path = Some(bp.clone());
                }
                if let Some(ref llm_sec) = file.llm {
                    llm = Some(LlmConfig {
                        provider: llm_sec.provider.clone(),
                        model: llm_sec.model.clone(),
                        base_url: llm_sec.base_url.clone(),
                        api_key_env: llm_sec.api_key_env.clone(),
                    });
                }
                if let Some(ref cd) = file.cache_dir {
                    cache_dir = Some(cd.clone());
                }
            }
        }

        // Env overrides CODE_FIXER_*
        if let Ok(v) = env::var("CODE_FIXER_PATH") {
            let p = PathBuf::from(&v);
            if p.is_absolute() {
                path = fs::canonicalize(&p).map_err(|e| format!("CODE_FIXER_PATH {:?}: {}", v, e))?;
            } else {
                path = env::current_dir()?.join(p);
                path = fs::canonicalize(&path).map_err(|e| format!("CODE_FIXER_PATH {:?}: {}", v, e))?;
            }
        }
        if let Ok(v) = env::var("CODE_FIXER_MODE") {
            let _ = v; // mode can be used later
        }
        if let Ok(v) = env::var("CODE_FIXER_EXCLUDE") {
            exclude = v.split(',').map(|s| s.trim().to_string()).collect();
        }
        if let Ok(v) = env::var("CODE_FIXER_STUB_SEVERITY") {
            stub_severity = parse_severity(&v);
        }
        if let Ok(v) = env::var("CODE_FIXER_STUB_SCAN_COMMENTS") {
            stub_scan_comments = v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes");
        }
        if let Ok(v) = env::var("CODE_FIXER_SANDBOX_ENABLED") {
            sandbox_enabled = v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes");
        }
        if let Ok(v) = env::var("CODE_FIXER_SANDBOX_CONFIG_FILE") {
            sandbox_config_file = Some(PathBuf::from(v));
        }
        if cli.no_sandbox {
            sandbox_enabled = false;
        }
        if let Ok(v) = env::var("CODE_FIXER_PARALLEL") {
            parallel = v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes");
        }

        if let Ok(v) = env::var("CODE_FIXER_BASELINE") {
            baseline_path = Some(PathBuf::from(v));
        }
        if let Ok(v) = env::var("CODE_FIXER_CACHE_DIR") {
            cache_dir = Some(PathBuf::from(v));
        }

        Ok(Config {
            path,
            exclude,
            stub_severity,
            stub_scan_comments,
            sandbox_enabled,
            sandbox_config_file,
            parallel,
            checkers_enable,
            baseline_path,
            scripts,
            custom_tools,
            llm,
            cache_dir,
        })
    }

    /// Resolve path to crate/workspace root: must contain Cargo.toml. Returns canonical path.
    pub fn resolve_crate_root(&self) -> Result<PathBuf, Box<dyn std::error::Error + Send + Sync>> {
        let p = &self.path;
        if p.is_dir() && p.join("Cargo.toml").is_file() {
            return Ok(p.clone());
        }
        Err(format!(
            "path is not a crate root (no Cargo.toml in {:?})",
            p
        ).into())
    }

    /// True if the given path (relative or absolute) should be excluded.
    pub fn is_excluded(&self, path: &Path) -> bool {
        let path_str = path.to_string_lossy();
        let path_str = path_str.replace('\\', "/");
        for pattern in &self.exclude {
            let pat = pattern.replace('\\', "/");
            if pat.ends_with('/') {
                if path_str.contains(&pat) || path_str.starts_with(pat.trim_end_matches('/')) {
                    return true;
                }
            } else if path_str.contains(&pat) || path_str.ends_with(&pat) {
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_file_parse_defaults() {
        let toml = r#"
            [stub]
            severity = "info"
            scan-comments = false
        "#;
        let file: ConfigFile = toml::from_str(toml).unwrap();
        assert_eq!(file.stub.as_ref().unwrap().severity.as_deref(), Some("info"));
        assert_eq!(file.stub.as_ref().unwrap().scan_comments, Some(false));
    }

    #[test]
    fn config_file_parse_exclude() {
        let toml = r#"
            exclude = ["target/", "out/", "vendor/"]
        "#;
        let file: ConfigFile = toml::from_str(toml).unwrap();
        assert_eq!(file.exclude, Some(vec!["target/".into(), "out/".into(), "vendor/".into()]));
    }

    #[test]
    fn config_file_parse_sandbox() {
        let toml = r#"
            [sandbox]
            enabled = false
            config-file = "/path/to/sandbox.toml"
        "#;
        let file: ConfigFile = toml::from_str(toml).unwrap();
        assert_eq!(file.sandbox.as_ref().unwrap().enabled, Some(false));
        assert_eq!(
            file.sandbox.as_ref().unwrap().config_file.as_ref().map(|p| p.to_string_lossy().to_string()),
            Some("/path/to/sandbox.toml".to_string())
        );
    }
}
