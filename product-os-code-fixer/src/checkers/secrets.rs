//! Secrets scan checker: in-process pattern detection for common secret patterns.

use crate::checkers::{Checker, RunContext};
use crate::finding::{Finding, Severity};
use crate::runner::CommandRunner;
use std::fs;
use std::path::Path;

/// Substrings that suggest a secret (case-insensitive); message to emit.
const PATTERNS: &[(&str, &str)] = &[
    ("api_key", "Possible API key"),
    ("apikey", "Possible API key"),
    ("password =", "Password assignment"),
    ("bearer ", "Bearer token"),
    ("sk-", "Secret key pattern"),
    ("AKIA", "AWS key pattern"),
];

#[cfg(feature = "secrets_scan")]
pub struct SecretsChecker;

#[cfg(feature = "secrets_scan")]
impl Checker for SecretsChecker {
    fn name(&self) -> &'static str {
        "secrets_scan"
    }

    fn run(
        &self,
        ctx: &RunContext<'_>,
        _runner: &mut dyn CommandRunner,
    ) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
        let mut findings = Vec::new();
        walk_rs(ctx.crate_root, ctx.crate_root, ctx.config, &mut findings)?;
        Ok(findings)
    }
}

fn walk_rs(
    base: &Path,
    dir: &Path,
    config: &crate::config::Config,
    findings: &mut Vec<Finding>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let entries = fs::read_dir(dir)?;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str == "target" || name_str == "out" || name_str.starts_with('.') {
                continue;
            }
            if config.is_excluded(&path) {
                continue;
            }
            walk_rs(base, &path, config, findings)?;
            continue;
        }
        if path.extension().map(|e| e == "rs").unwrap_or(false)
            || path.extension().map(|e| e == "toml").unwrap_or(false)
        {
            if config.is_excluded(&path) {
                continue;
            }
            let content = fs::read_to_string(&path)?;
            let rel = path.strip_prefix(base).unwrap_or(&path);
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            let content_lower = content.to_lowercase();
            for (pat, desc) in PATTERNS {
                for (line_num, line) in content_lower.lines().enumerate() {
                    if line.contains(pat.to_lowercase().as_str()) {
                        findings.push(Finding {
                            path: rel_str.clone(),
                            line: Some((line_num + 1) as u32),
                            span: None,
                            severity: Severity::Error,
                            category: "secrets".to_string(),
                            message: desc.to_string(),
                            suggestion: Some("Remove or rotate the secret".to_string()),
                            remediation_url: None,
                            output: None,
                        });
                    }
                }
            }
        }
    }
    Ok(())
}
