//! Custom tools checker: run allowlisted commands from config, parse output.

use crate::checkers::{Checker, RunContext};
use crate::config::CustomToolEntry;
use crate::finding::{Finding, Severity};
use crate::runner::CommandRunner;
use std::path::Path;

#[cfg(feature = "custom_tools")]
pub struct CustomToolsChecker {
    pub entries: Vec<CustomToolEntry>,
}

#[cfg(feature = "custom_tools")]
impl CustomToolsChecker {
    pub fn new(entries: Vec<CustomToolEntry>) -> Self {
        Self { entries }
    }
}

#[cfg(feature = "custom_tools")]
impl Checker for CustomToolsChecker {
    fn name(&self) -> &'static str {
        "custom_tools"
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
            let out = runner.run(entry.command.as_str(), &args, Some(ctx.crate_root))?;
            let parser = entry.output_parser.as_deref().unwrap_or("line");
            let findings = match parser {
                "json" => parse_json_output(&out.stdout, &out.stderr).map_err(|error| {
                    let cause = match error.classify() {
                        serde_json::error::Category::Io => "json_io",
                        serde_json::error::Category::Syntax => "json_syntax",
                        serde_json::error::Category::Data => "json_data",
                        serde_json::error::Category::Eof => "json_eof",
                    };
                    crate::logging::observe(&crate::logging::OPERATION_FAILED, crate::logging::Observation {
                        reason: "invalid_tool_output",
                        explanation: "The custom tool output could not be decoded as a findings array. Check the configured output parser and tool result format.",
                        stage: "output_decode",
                        outcome: "failed",
                        cause: Some(cause),
                        checker: Some("custom_tools"),
                        findings: None,
                        duration_ms: None,
                    });
                    std::io::Error::new(std::io::ErrorKind::InvalidData, "custom tool output was not a valid findings array")
                })?,
                "regex" => parse_regex_output(
                    &out.stdout,
                    &out.stderr,
                    entry.pattern.as_deref().unwrap_or("(.+):(\\d+):(.+)"),
                    ctx.crate_root,
                ),
                _ => parse_line_output(&out.stdout, &out.stderr, ctx.crate_root),
            };
            all.extend(findings);
        }
        Ok(all)
    }
}

fn parse_line_output(stdout: &str, stderr: &str, crate_root: &Path) -> Vec<Finding> {
    let crate_str = crate_root.to_string_lossy().replace('\\', "/");
    let mut findings = Vec::new();
    for line in stdout.lines().chain(stderr.lines()) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let parts: Vec<&str> = line.splitn(3, ':').collect();
        if parts.len() >= 3 {
            let path = parts[0].trim();
            let line_no: u32 = parts[1].trim().parse().unwrap_or(0);
            let path_rel = if path.contains(&crate_str) {
                path.replace(&crate_str, "")
                    .trim_start_matches('/')
                    .to_string()
            } else {
                path.to_string()
            };
            findings.push(Finding {
                path: path_rel,
                line: if line_no > 0 { Some(line_no) } else { None },
                span: None,
                severity: Severity::Warning,
                category: "custom_tool".to_string(),
                message: parts[2].trim().to_string(),
                suggestion: None,
                remediation_url: None,
                output: None,
            });
        }
    }
    findings
}

fn parse_regex_output(
    stdout: &str,
    stderr: &str,
    _pattern: &str,
    crate_root: &Path,
) -> Vec<Finding> {
    parse_line_output(stdout, stderr, crate_root)
}

fn parse_json_output(stdout: &str, stderr: &str) -> Result<Vec<Finding>, serde_json::Error> {
    let s = if stdout.trim().is_empty() {
        stderr
    } else {
        stdout
    };
    serde_json::from_str(s)
}

#[cfg(all(test, feature = "custom_tools"))]
mod tests {
    use super::*;
    use crate::runner::RunOutput;

    struct OutputRunner(&'static str, &'static str);
    impl CommandRunner for OutputRunner {
        fn run(
            &mut self,
            _: &str,
            _: &[&str],
            _: Option<&Path>,
        ) -> Result<RunOutput, Box<dyn std::error::Error + Send + Sync>> {
            Ok(RunOutput {
                stdout: self.0.into(),
                stderr: self.1.into(),
                exit_code: 0,
                success: true,
            })
        }
    }

    #[test]
    fn malformed_tool_output_is_an_error_and_empty_arrays_remain_valid() {
        let config = crate::config::Config::default();
        let ctx = RunContext {
            crate_root: Path::new("."),
            config: &config,
        };
        let checker = CustomToolsChecker::new(vec![CustomToolEntry {
            command: "tool".into(),
            args: None,
            output_parser: Some("json".into()),
            pattern: None,
        }]);
        let error = checker
            .run(&ctx, &mut OutputRunner("PRIVATE_PAYLOAD", ""))
            .unwrap_err();
        assert!(!error.to_string().contains("PRIVATE_PAYLOAD"));
        assert!(checker
            .run(&ctx, &mut OutputRunner("", "[]"))
            .unwrap()
            .is_empty());
    }
}
