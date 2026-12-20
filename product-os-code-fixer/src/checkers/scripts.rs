//! Scripts checker: run config-defined scripts via runner, parse stdout to findings.

use crate::checkers::{Checker, RunContext};
use crate::config::ScriptEntry;
use crate::finding::{Finding, Severity};
use crate::runner::CommandRunner;
use std::path::Path;

#[cfg(feature = "scripts")]
pub struct ScriptsChecker {
    pub entries: Vec<ScriptEntry>,
}

#[cfg(feature = "scripts")]
impl ScriptsChecker {
    pub fn new(entries: Vec<ScriptEntry>) -> Self {
        Self { entries }
    }
}

#[cfg(feature = "scripts")]
impl Checker for ScriptsChecker {
    fn name(&self) -> &'static str {
        "scripts"
    }

    fn run(
        &self,
        ctx: &RunContext<'_>,
        runner: &mut dyn CommandRunner,
    ) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
        let mut all = Vec::new();
        for entry in &self.entries {
            let args: Vec<&str> = entry
                .args
                .as_deref()
                .map(|a| a.iter().map(String::as_str).collect())
                .unwrap_or_default();
            let out = runner.run(entry.path.as_str(), &args, Some(ctx.crate_root))?;
            let findings = parse_script_stdout(&out.stdout, &out.stderr, ctx.crate_root);
            all.extend(findings);
        }
        Ok(all)
    }
}

/// Parse "path:line: message" or "path:line:col: message" from stdout/stderr.
fn parse_script_stdout(
    stdout: &str,
    stderr: &str,
    crate_root: &Path,
) -> Vec<Finding> {
    let mut findings = Vec::new();
    let crate_str = crate_root.to_string_lossy().replace('\\', "/");
    for line in stdout.lines().chain(stderr.lines()) {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.splitn(4, ':').collect();
        let (path, line_no, msg) = if parts.len() >= 4 {
            let line_no: u32 = parts[1].trim().parse().unwrap_or(0);
            let col: u32 = parts[2].trim().parse().unwrap_or(0);
            let msg = if col > 0 {
                format!("{}:{}", parts[3].trim(), col)
            } else {
                parts[3].trim().to_string()
            };
            (parts[0].trim(), line_no, msg)
        } else if parts.len() == 3 {
            let line_no: u32 = parts[1].trim().parse().unwrap_or(0);
            (parts[0].trim(), line_no, parts[2].trim().to_string())
        } else {
            continue;
        };
        let path_rel = if path.contains(&crate_str) {
            path.replace(&crate_str, "").trim_start_matches('/').to_string()
        } else {
            path.to_string()
        };
        findings.push(Finding {
            path: path_rel,
            line: if line_no > 0 { Some(line_no) } else { None },
            span: None,
            severity: Severity::Warning,
            category: "script".to_string(),
            message: msg,
            suggestion: None,
            remediation_url: None,
            output: None,
        });
    }
    findings
}
