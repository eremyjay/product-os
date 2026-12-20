//! Human, JSON, and SARIF report formatters; optional output file.

use crate::finding::{Finding, Severity};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

/// CLI value for --format.
#[derive(clap::ValueEnum, Debug, Clone, Copy)]
pub enum OutputFormat {
    Human,
    Json,
    Sarif,
    /// Machine-readable suggestions for editors/IDEs: path, range, replacement_text, description.
    SuggestionsJson,
}

/// Internal format for writing.
pub enum ReportFormat {
    Human,
    Json,
    Sarif,
    SuggestionsJson,
}

/// One structured suggestion for IDE/editor consumption.
#[derive(serde::Serialize)]
pub struct StructuredSuggestion {
    pub path: String,
    pub range: SuggestionRange,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replacement_text: Option<String>,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

#[derive(serde::Serialize)]
pub struct SuggestionRange {
    pub start_line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_col: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_col: Option<u32>,
}

/// One line per finding: path:line: severity: message (optional "See: url"); if output is set, append indented.
pub(crate) fn format_human(findings: &[Finding]) -> String {
    let mut out = String::new();
    for f in findings {
        let line = f
            .line
            .map(|l| l.to_string())
            .unwrap_or_else(|| "-".to_string());
        out.push_str(&format!(
            "{}:{}: {}: {}",
            f.path,
            line,
            format!("{:?}", f.severity).to_lowercase(),
            f.message
        ));
        if let Some(ref url) = f.remediation_url {
            out.push_str(&format!(" (See: {})", url));
        }
        out.push('\n');
        if let Some(ref output) = f.output {
            for output_line in output.lines() {
                out.push_str("  | ");
                out.push_str(output_line);
                out.push('\n');
            }
        }
    }
    out
}

/// JSON array of Finding objects.
pub(crate) fn format_json(findings: &[Finding]) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(findings)
}

/// SARIF 2.1.0: one run with results and rules; remediation URLs in result metadata.
pub(crate) fn format_sarif(findings: &[Finding]) -> Result<String, serde_json::Error> {
    let mut rule_ids = std::collections::HashSet::new();
    for f in findings {
        rule_ids.insert(format!("{}/{}", f.category, f.message));
    }
    let rules: Vec<serde_json::Value> = rule_ids
        .iter()
        .map(|id| {
            serde_json::json!({
                "id": id,
                "shortDescription": { "text": id },
                "defaultConfiguration": { "level": "warning" }
            })
        })
        .collect();

    let results: Vec<serde_json::Value> = findings
        .iter()
        .map(|f| {
            let rule_id = format!("{}/{}", f.category, f.message);
            let level = match f.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
                Severity::Info => "note",
            };
            let msg_text = match &f.output {
                Some(out) => format!("{}\n\n{}", f.message, out),
                None => f.message.clone(),
            };
            let mut result = serde_json::json!({
                "ruleId": rule_id,
                "level": level,
                "message": { "text": msg_text },
                "locations": [{
                    "physicalLocation": {
                        "artifactLocation": { "uri": f.path },
                        "region": {
                            "startLine": f.line.unwrap_or(1),
                            "startColumn": 1_u32
                        }
                    }
                }]
            });
            if let Some(ref url) = f.remediation_url {
                result["suppressions"] = serde_json::json!([]);
                result["properties"] = serde_json::json!({ "remediationUrl": url });
            }
            result
        })
        .collect();

    let run = serde_json::json!({
        "tool": {
            "driver": {
                "name": "code-fixer",
                "version": env!("CARGO_PKG_VERSION"),
                "rules": rules
            }
        },
        "results": results
    });

    let sarif = serde_json::json!({
        "$schema": "https://raw.githubusercontent.com/oasis-tcs/sarif-spec/master/Schemata/sarif-schema-2.1.0.json",
        "version": "2.1.0",
        "runs": [run]
    });
    serde_json::to_string_pretty(&sarif)
}

/// Build structured suggestions from findings for --format suggestions-json.
pub fn findings_to_suggestions(findings: &[Finding]) -> Vec<StructuredSuggestion> {
    findings
        .iter()
        .map(|f| {
            let (start_col, end_col) = parse_span(f);
            let line = f.line.unwrap_or(1);
            let cmd = f
                .suggestion
                .as_ref()
                .filter(|s| s.starts_with("cargo ") || s.contains("run"))
                .cloned();
            StructuredSuggestion {
                path: f.path.clone(),
                range: SuggestionRange {
                    start_line: line,
                    end_line: None,
                    start_col,
                    end_col,
                },
                replacement_text: f.suggestion.clone(),
                description: f.message.clone(),
                command: cmd,
            }
        })
        .collect()
}

fn parse_span(f: &Finding) -> (Option<u32>, Option<u32>) {
    if let Some(ref s) = f.span {
        if let Some((a, b)) = s.split_once('-') {
            let start: Option<u32> = a.split(':').next_back().and_then(|x| x.parse().ok());
            let end: Option<u32> = b.split(':').next_back().and_then(|x| x.parse().ok());
            return (start, end);
        }
    }
    (None, None)
}

/// JSON array of StructuredSuggestion for --format suggestions-json.
pub(crate) fn format_suggestions_json(findings: &[Finding]) -> Result<String, serde_json::Error> {
    let suggestions = findings_to_suggestions(findings);
    serde_json::to_string_pretty(&suggestions)
}

/// Emit a unified diff (patch) for suggest mode. Findings without replacement text become comment lines in the patch.
pub fn format_unified_diff(findings: &[Finding]) -> String {
    use std::collections::BTreeMap;
    let mut by_path: BTreeMap<String, Vec<&Finding>> = BTreeMap::new();
    for f in findings {
        by_path.entry(f.path.clone()).or_default().push(f);
    }
    let mut out = String::new();
    for (path, list) in by_path {
        let path_esc = path.replace('\\', "/");
        out.push_str(&format!("--- a/{}\n+++ b/{}\n", path_esc, path_esc));
        for f in list {
            let line = f.line.unwrap_or(1);
            out.push_str(&format!("@@ -{},1 +{},1 @@\n", line, line));
            if let Some(ref s) = f.suggestion {
                out.push_str(&format!("-// {}\n+// suggestion: {}\n", f.message, s));
            } else {
                out.push_str(&format!("+// {}: {}\n", path_esc, f.message));
            }
        }
    }
    if out.is_empty() {
        out.push_str("# No suggested edits (no findings with suggestions)\n");
    }
    out
}

/// Write report to stdout or to output_file (creating parent dirs if needed).
pub fn write_report(
    findings: &[Finding],
    format: ReportFormat,
    output_file: Option<&Path>,
) -> io::Result<()> {
    let content = match format {
        ReportFormat::Human => format_human(findings),
        ReportFormat::Json => {
            format_json(findings).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?
        }
        ReportFormat::Sarif => {
            format_sarif(findings).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?
        }
        ReportFormat::SuggestionsJson => format_suggestions_json(findings)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?,
    };

    write_content(&content, output_file, findings.len())
}

/// Write formatted output to the selected destination.
pub fn write_content(
    content: &str,
    output_file: Option<&Path>,
    finding_count: usize,
) -> io::Result<()> {
    let result = (|| {
        if let Some(path) = output_file {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(path, content)?;
        } else {
            io::stdout().lock().write_all(content.as_bytes())?;
        }
        Ok(())
    })();
    use crate::logging::{observe, Observation, OPERATION_FAILED, REPORT_WRITE};
    let (descriptor, reason, explanation, outcome, cause) = match &result {
        Ok(()) => (&REPORT_WRITE, "written", "The report write returned successfully. Downstream consumption is unconfirmed.", "completed", None),
        Err(error) => (&OPERATION_FAILED, "report_write_failed", "The report could not be written to the selected destination. Check output availability and permissions.", "failed", Some(crate::logging::io_reason(error))),
    };
    observe(
        descriptor,
        Observation {
            reason,
            explanation,
            stage: "report_write",
            outcome,
            cause,
            checker: None,
            findings: Some(finding_count),
            duration_ms: None,
        },
    );
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finding::{Finding, Severity};

    fn sample_finding() -> Finding {
        Finding {
            path: "src/foo.rs".to_string(),
            line: Some(10),
            span: None,
            severity: Severity::Warning,
            category: "stub".to_string(),
            message: "todo macro".to_string(),
            suggestion: None,
            remediation_url: None,
            output: None,
        }
    }

    #[test]
    fn human_output_contains_path_and_message() {
        let findings = vec![sample_finding()];
        let out = format_human(&findings);
        assert!(out.contains("src/foo.rs"));
        assert!(out.contains("10"));
        assert!(out.contains("warning"));
        assert!(out.contains("todo macro"));
    }

    #[test]
    fn json_is_valid_and_contains_finding() {
        let findings = vec![sample_finding()];
        let json = format_json(&findings).unwrap();
        let parsed: Vec<Finding> = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].path, "src/foo.rs");
        assert_eq!(parsed[0].message, "todo macro");
    }
}
