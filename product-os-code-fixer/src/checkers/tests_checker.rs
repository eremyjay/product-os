//! Tests checker: run cargo test, map failures to findings.

use crate::checkers::{Checker, RunContext};
use crate::finding::{Finding, Severity};
use crate::runner::CommandRunner;
use std::path::Path;

#[cfg(feature = "tests_checker")]
pub struct TestsChecker;

#[cfg(feature = "tests_checker")]
impl Checker for TestsChecker {
    fn name(&self) -> &'static str {
        "tests"
    }

    fn run(
        &self,
        ctx: &RunContext<'_>,
        runner: &mut dyn CommandRunner,
    ) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
        let out = runner.run(
            "cargo",
            &["test", "--no-fail-fast", "--", "--nocapture"],
            Some(ctx.crate_root),
        )?;
        if out.success {
            return Ok(Vec::new());
        }
        Ok(parse_test_output(&out.stdout, &out.stderr, ctx.crate_root))
    }
}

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

fn parse_test_output(stdout: &str, stderr: &str, crate_root: &Path) -> Vec<Finding> {
    let mut findings = Vec::new();
    let crate_str = crate_root.to_string_lossy().replace('\\', "/");
    for line in stdout.lines().chain(stderr.lines()) {
        let line = line.trim();
        if line.starts_with("thread '") && line.contains("panicked at") {
            let msg = line
                .trim_start_matches("thread '")
                .split("' panicked at")
                .nth(1)
                .unwrap_or(line)
                .trim()
                .to_string();
            findings.push(Finding {
                path: "tests".to_string(),
                line: None,
                span: None,
                severity: Severity::Error,
                category: "test".to_string(),
                message: msg,
                suggestion: None,
                remediation_url: None,
                output: None,
            });
        }
        if line.contains(".rs:") {
            let parts: Vec<&str> = line.split(':').collect();
            if parts.len() >= 3 {
                let path = parts[0].trim();
                let line_no: u32 = parts[1].trim().parse().unwrap_or(0);
                let path_rel = if path.contains(&crate_str) {
                    path.replace(&crate_str, "").trim_start_matches('/').to_string()
                } else {
                    path.to_string()
                };
                findings.push(Finding {
                    path: path_rel,
                    line: if line_no > 0 { Some(line_no) } else { None },
                    span: None,
                    severity: Severity::Error,
                    category: "test".to_string(),
                    message: parts[2..].join(":").trim().to_string(),
                    suggestion: None,
                    remediation_url: None,
                    output: None,
                });
            }
        }
    }
    if findings.is_empty() && (!stdout.is_empty() || !stderr.is_empty()) {
        findings.push(Finding {
            path: ".".to_string(),
            line: None,
            span: None,
            severity: Severity::Error,
            category: "test".to_string(),
            message: "cargo test failed".to_string(),
            suggestion: Some("run: cargo test".to_string()),
            remediation_url: None,
            output: truncate_output(stdout, stderr, 2048),
        });
    }
    findings
}
