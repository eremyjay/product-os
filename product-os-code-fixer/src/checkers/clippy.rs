//! Clippy checker: run cargo clippy --message-format=json, parse to Finding.

use crate::checkers::{Checker, RunContext};
use crate::finding::{Finding, Severity};
use crate::runner::CommandRunner;
use std::path::Path;

const CLIPPY_LINT_DOC_BASE: &str = "https://rust-lang.github.io/rust-clippy/master/index.html";

pub struct ClippyChecker;

impl Checker for ClippyChecker {
    fn name(&self) -> &'static str {
        "clippy"
    }

    fn can_apply(&self) -> bool {
        true
    }

    fn run(
        &self,
        ctx: &RunContext<'_>,
        runner: &mut dyn CommandRunner,
    ) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
        let out = runner.run(
            "cargo",
            &[
                "clippy",
                "--message-format=json",
                "--no-deps",
                "--",
                "-D",
                "warnings",
            ],
            Some(ctx.crate_root),
        )?;
        parse_clippy_json(&out.stdout, &out.stderr, ctx.crate_root)
    }

    fn apply(
        &self,
        ctx: &RunContext<'_>,
        runner: &mut dyn CommandRunner,
        dry_run: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        if dry_run {
            eprintln!("Would run: cargo clippy --fix --allow-dirty --allow-staged");
            return Ok(());
        }
        let _ = runner.run(
            "cargo",
            &["clippy", "--fix", "--allow-dirty", "--allow-staged", "--", "-D", "warnings"],
            Some(ctx.crate_root),
        )?;
        Ok(())
    }
}

fn parse_clippy_json(
    stdout: &str,
    stderr: &str,
    crate_root: &Path,
) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
    let mut findings = Vec::new();
    let crate_root_str = crate_root.to_string_lossy().replace('\\', "/");

    for line in stdout.lines().chain(stderr.lines()) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(parsed) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let reason = parsed.get("reason").and_then(|r| r.as_str());
        if reason != Some("compiler-message") {
            continue;
        }
        let message = match parsed.get("message") {
            Some(m) => m,
            None => continue,
        };
        let level = message
            .get("level")
            .and_then(|l| l.as_str())
            .unwrap_or("warning");
        let severity = match level {
            "error" => Severity::Error,
            "warning" => Severity::Warning,
            _ => Severity::Info,
        };
        let msg_text = message
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("clippy diagnostic");
        let code = message.get("code").and_then(|c| c.get("code")).and_then(|c| c.as_str());
        let remediation_url = code.map(clippy_lint_url);

        let (path, line_no) = message
            .get("spans")
            .and_then(|s| s.as_array())
            .and_then(|a| a.first())
            .map(|s| {
                let file = s.get("file_name").and_then(|f| f.as_str()).unwrap_or("");
                let line = s.get("line_start").and_then(|l| l.as_u64()).unwrap_or(0) as u32;
                (file.to_string(), line)
            })
            .unwrap_or_else(|| ("".to_string(), 0));

        let path_rel = if path.contains(&crate_root_str) {
            path.replace(&crate_root_str, "").trim_start_matches('/').to_string()
        } else {
            path
        };
        if path_rel.is_empty() {
            continue;
        }

        let suggestion = Some("run: cargo clippy --fix --allow-dirty --allow-staged".to_string());
        findings.push(Finding {
            path: path_rel,
            line: if line_no > 0 { Some(line_no) } else { None },
            span: None,
            severity,
            category: "clippy".to_string(),
            message: msg_text.to_string(),
            suggestion,
            remediation_url,
            output: None,
        });
    }
    Ok(findings)
}

fn clippy_lint_url(code: &str) -> String {
    let slug = code.trim_start_matches("clippy::").replace("::", "_");
    format!("{}#{}", CLIPPY_LINT_DOC_BASE, slug)
}
