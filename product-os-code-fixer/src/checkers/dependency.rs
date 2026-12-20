//! Dependency checkers: cargo outdated, cargo udeps.

use crate::checkers::{Checker, RunContext};
use crate::finding::{Finding, Severity};
use crate::runner::CommandRunner;

#[cfg(feature = "dependency_checkers")]
pub struct DependencyCheckers;

#[cfg(feature = "dependency_checkers")]
impl Checker for DependencyCheckers {
    fn name(&self) -> &'static str {
        "dependency_checkers"
    }

    fn run(
        &self,
        ctx: &RunContext<'_>,
        runner: &mut dyn CommandRunner,
    ) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
        let mut all = Vec::new();
        if let Ok(out) = runner.run("cargo", &["outdated"], Some(ctx.crate_root)) {
            for line in out.stdout.lines().chain(out.stderr.lines()) {
                if line.contains("outdated") || line.contains("->") {
                    all.push(Finding {
                        path: "Cargo.toml".to_string(),
                        line: None,
                        span: None,
                        severity: Severity::Info,
                        category: "deps".to_string(),
                        message: line.trim().to_string(),
                        suggestion: Some("run: cargo update".to_string()),
                        remediation_url: None,
                        output: None,
                    });
                }
            }
        }
        if let Ok(out) = runner.run("cargo", &["udeps"], Some(ctx.crate_root)) {
            if !out.success {
                for line in out.stdout.lines().chain(out.stderr.lines()) {
                    if line.contains("unused") || line.contains("udeps") {
                        all.push(Finding {
                            path: "Cargo.toml".to_string(),
                            line: None,
                            span: None,
                            severity: Severity::Warning,
                            category: "deps".to_string(),
                            message: line.trim().to_string(),
                            suggestion: Some("remove unused dependencies".to_string()),
                            remediation_url: None,
                            output: None,
                        });
                    }
                }
            }
        }
        Ok(all)
    }
}
