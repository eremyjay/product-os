//! Rustfmt checker: run cargo fmt -- --check, then apply with cargo fmt.

use crate::checkers::{Checker, RunContext};
use crate::finding::{Finding, Severity};
use crate::runner::CommandRunner;
use std::path::Path;

const RUSTFMT_DOC_URL: &str = "https://doc.rust-lang.org/rustfmt/";

/// Truncate combined stdout/stderr to a max character count for inclusion in findings.
fn truncate_output(stdout: &str, stderr: &str, max_chars: usize) -> Option<String> {
    let combined = format!("{}{}", stdout, if stderr.is_empty() { "" } else { "\n" });
    let combined = format!("{}{}", combined, stderr);
    let combined = combined.trim();
    if combined.is_empty() {
        return None;
    }
    let out = if combined.len() <= max_chars {
        combined.to_string()
    } else {
        format!("{}... (truncated)", &combined[..max_chars])
    };
    Some(out)
}

pub struct RustfmtChecker;

impl Checker for RustfmtChecker {
    fn name(&self) -> &'static str {
        "rustfmt"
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
            &["fmt", "--", "--check"],
            Some(ctx.crate_root),
        )?;
        if out.success {
            return Ok(Vec::new());
        }
        parse_rustfmt_output(&out.stdout, &out.stderr, ctx.crate_root)
    }

    fn apply(
        &self,
        ctx: &RunContext<'_>,
        runner: &mut dyn CommandRunner,
        dry_run: bool,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        if dry_run {
            eprintln!("Would run: cargo fmt");
            return Ok(());
        }
        let _ = runner.run("cargo", &["fmt"], Some(ctx.crate_root))?;
        Ok(())
    }
}

fn parse_rustfmt_output(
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
        // "Diff in /path/to/file.rs" or just a path
        let path = if line.starts_with("Diff in ") {
            line.trim_start_matches("Diff in ").trim()
        } else if line.ends_with(".rs") && (line.contains('/') || line.contains('\\')) {
            line
        } else {
            continue;
        };

        let path_rel = if path.contains(&crate_root_str) {
            path.replace(&crate_root_str, "").trim_start_matches('/').replace('\\', "/")
        } else {
            path.replace('\\', "/")
        };

        findings.push(Finding {
            path: path_rel.clone(),
            line: None,
            span: None,
            severity: Severity::Warning,
            category: "rustfmt".to_string(),
            message: "formatting check failed; run: cargo fmt".to_string(),
            suggestion: Some("run: cargo fmt".to_string()),
            remediation_url: Some(RUSTFMT_DOC_URL.to_string()),
            output: None,
        });
    }

    if findings.is_empty() {
        let out_snippet = truncate_output(stdout, stderr, 2048);
        findings.push(Finding {
            path: ".".to_string(),
            line: None,
            span: None,
            severity: Severity::Warning,
            category: "rustfmt".to_string(),
            message: "formatting check failed; run: cargo fmt".to_string(),
            suggestion: Some("run: cargo fmt".to_string()),
            remediation_url: Some(RUSTFMT_DOC_URL.to_string()),
            output: out_snippet,
        });
    }
    Ok(findings)
}
