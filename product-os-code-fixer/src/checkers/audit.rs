//! Audit checker: run cargo audit --json, map vulnerabilities to findings.

use crate::checkers::{Checker, RunContext};
use crate::finding::{Finding, Severity};
use crate::runner::CommandRunner;

pub struct AuditChecker;

impl Checker for AuditChecker {
    fn name(&self) -> &'static str {
        "audit"
    }

    fn run(
        &self,
        ctx: &RunContext<'_>,
        runner: &mut dyn CommandRunner,
    ) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
        let out = match runner.run("cargo", &["audit", "--json"], Some(ctx.crate_root)) {
            Ok(o) => o,
            Err(_) => return Ok(Vec::new()),
        };
        if !out.success && out.stderr.contains("not found") {
            return Ok(Vec::new());
        }
        parse_audit_json(&out.stdout, &out.stderr)
    }
}

fn parse_audit_json(
    stdout: &str,
    stderr: &str,
) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
    let mut findings = Vec::new();
    let s = if stdout.trim().is_empty() { stderr } else { stdout };

    let parsed: serde_json::Value = match serde_json::from_str(s) {
        Ok(v) => v,
        Err(_) => return Ok(findings),
    };
    let vulns = parsed
        .get("vulnerabilities")
        .or_else(|| parsed.get("Vulnerabilities"))
        .and_then(|v| v.as_object());
    let vulns = match vulns {
        Some(o) => o.get("list").or_else(|| o.get("list")).and_then(|l| l.as_array()),
        None => parsed.get("list").and_then(|l| l.as_array()),
    };
    let vulns = match vulns {
        Some(a) => a,
        None => return Ok(findings),
    };

    for v in vulns {
        let id = v.get("id").or_else(|| v.get("advisory").and_then(|a| a.get("id")))
            .and_then(|i| i.as_str())
            .unwrap_or("unknown");
        let title = v.get("title")
            .or_else(|| v.get("advisory").and_then(|a| a.get("title")))
            .and_then(|t| t.as_str())
            .unwrap_or("vulnerability");
        let package = v.get("package").and_then(|p| p.as_str())
            .or_else(|| v.get("packages").and_then(|arr| arr.as_array()).and_then(|a| a.first()).and_then(|p| p.get("name")).and_then(|n| n.as_str()))
            .unwrap_or("?");
        let severity = v.get("severity").and_then(|s| s.as_str())
            .unwrap_or("high");
        let sev = match severity.to_lowercase().as_str() {
            "critical" | "high" => Severity::Error,
            "medium" => Severity::Warning,
            _ => Severity::Info,
        };
        findings.push(Finding {
            path: format!("Cargo.toml (dependency {})", package),
            line: None,
            span: None,
            severity: sev,
            category: "audit".to_string(),
            message: format!("{}: {}", id, title),
            suggestion: Some("update dependencies (cargo update, or bump versions)".to_string()),
            remediation_url: None,
            output: None,
        });
    }
    Ok(findings)
}
