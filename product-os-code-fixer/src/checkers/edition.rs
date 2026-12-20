//! Edition checker: cargo fix --edition --dry-run for migration hints.

use crate::checkers::{Checker, RunContext};
use crate::finding::{Finding, Severity};
use crate::runner::CommandRunner;

#[cfg(feature = "edition")]
pub struct EditionChecker;

#[cfg(feature = "edition")]
impl Checker for EditionChecker {
    fn name(&self) -> &'static str {
        "edition"
    }

    fn run(
        &self,
        ctx: &RunContext<'_>,
        runner: &mut dyn CommandRunner,
    ) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
        let out = runner.run(
            "cargo",
            &["fix", "--edition", "--allow-dirty", "--dry-run"],
            Some(ctx.crate_root),
        )?;
        if out.success {
            return Ok(Vec::new());
        }
        let mut findings = Vec::new();
        fn truncate(s: &str, max: usize) -> Option<String> {
            let t = s.trim();
            if t.is_empty() {
                return None;
            }
            Some(if t.len() <= max {
                t.to_string()
            } else {
                format!("{}... (truncated)", &t[..max])
            })
        }
        for line in out.stdout.lines().chain(out.stderr.lines()) {
            let line = line.trim();
            if line.contains("edition") || line.contains("migration") || line.contains("fix") {
                findings.push(Finding {
                    path: "Cargo.toml".to_string(),
                    line: None,
                    span: None,
                    severity: Severity::Info,
                    category: "edition".to_string(),
                    message: line.to_string(),
                    suggestion: Some("run: cargo fix --edition --allow-dirty".to_string()),
                    remediation_url: Some(
                        "https://doc.rust-lang.org/edition-guide/".to_string(),
                    ),
                    output: None,
                });
            }
        }
        if findings.is_empty() {
            let out_snippet = truncate(
                &format!("{}{}", out.stdout, out.stderr),
                2048,
            );
            findings.push(Finding {
                path: "Cargo.toml".to_string(),
                line: None,
                span: None,
                severity: Severity::Info,
                category: "edition".to_string(),
                message: "cargo fix --edition reported changes".to_string(),
                suggestion: Some("run: cargo fix --edition --allow-dirty".to_string()),
                remediation_url: Some(
                    "https://doc.rust-lang.org/edition-guide/".to_string(),
                ),
                output: out_snippet,
            });
        }
        Ok(findings)
    }
}
