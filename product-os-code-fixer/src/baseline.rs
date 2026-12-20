//! Baseline file: fingerprint findings, filter to "new" ones, --update-baseline.

use crate::finding::Finding;
use crate::logging::{BASELINE_FINISHED, OPERATION_FAILED, Observation, observe};
use std::collections::HashSet;
use std::path::Path;

#[track_caller]
fn baseline_failure(
    stage: &'static str,
    reason: &'static str,
    explanation: &'static str,
    cause: &'static str,
) {
    observe(
        &OPERATION_FAILED,
        Observation {
            reason,
            explanation,
            stage,
            outcome: "failed",
            cause: Some(cause),
            checker: None,
            findings: None,
            duration_ms: None,
        },
    );
}

#[track_caller]
fn baseline_finished(stage: &'static str, reason: &'static str, count: usize) {
    observe(
        &BASELINE_FINISHED,
        Observation {
            reason,
            explanation: "The baseline operation returned. A missing baseline is treated as empty. File consumption or durability is unconfirmed.",
            stage,
            outcome: "completed",
            cause: None,
            checker: None,
            findings: Some(count),
            duration_ms: None,
        },
    );
}

fn json_reason(error: &serde_json::Error) -> &'static str {
    match error.classify() {
        serde_json::error::Category::Io => "json_io",
        serde_json::error::Category::Syntax => "json_syntax",
        serde_json::error::Category::Data => "json_data",
        serde_json::error::Category::Eof => "json_eof",
    }
}

/// A fingerprint for a finding: category + path + line + message (stable for baseline comparison).
fn fingerprint(f: &Finding) -> String {
    let line = f
        .line
        .map(|l| l.to_string())
        .unwrap_or_else(|| "*".to_string());
    format!("{}:{}:{}:{}", f.category, f.path, line, f.message)
}

/// Load baseline fingerprints from a JSON file (one fingerprint per line or JSON array).
pub fn load_baseline(
    path: &Path,
) -> Result<HashSet<String>, Box<dyn std::error::Error + Send + Sync>> {
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            baseline_finished("baseline_read", "baseline_absent", 0);
            return Ok(HashSet::new());
        }
        Err(error) => {
            baseline_failure(
                "baseline_read",
                "baseline_read_failed",
                "The baseline could not be read. Findings are treated as new when loading fails.",
                crate::logging::io_reason(&error),
            );
            return Err(error.into());
        }
    };
    let list: Vec<String> = serde_json::from_str(&content).inspect_err(|error| {
        baseline_failure("baseline_parse", "baseline_parse_failed",
            "The baseline is not a valid JSON array of fingerprints. Findings are treated as new when loading fails.", json_reason(error));
    })?;
    baseline_finished("baseline_read", "baseline_loaded", list.len());
    Ok(list.into_iter().collect())
}

/// Save baseline: write fingerprints (as JSON array) to path.
pub fn save_baseline(
    path: &Path,
    findings: &[Finding],
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let fps: Vec<String> = findings.iter().map(fingerprint).collect();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).inspect_err(|error| {
            baseline_failure("baseline_directory", "baseline_directory_failed",
                "The baseline parent directory could not be created. Check directory availability and permissions.", crate::logging::io_reason(error));
        })?;
    }
    let content = serde_json::to_string_pretty(&fps).inspect_err(|error| {
        baseline_failure(
            "baseline_encode",
            "baseline_encode_failed",
            "Baseline fingerprints could not be encoded as JSON.",
            json_reason(error),
        );
    })?;
    std::fs::write(path, content).inspect_err(|error| {
        baseline_failure("baseline_write", "baseline_write_failed",
            "The baseline write failed. The destination may have been truncated or partially written; inspect it before reuse.", crate::logging::io_reason(error));
    })?;
    baseline_finished("baseline_write", "baseline_saved", fps.len());
    Ok(())
}

/// Filter findings to only those not in the baseline (i.e. "new" findings).
pub fn filter_to_new(findings: &[Finding], baseline: &HashSet<String>) -> Vec<Finding> {
    findings
        .iter()
        .filter(|f| !baseline.contains(&fingerprint(f)))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finding::Severity;

    fn finding(path: &str, line: u32, msg: &str) -> Finding {
        Finding {
            path: path.to_string(),
            line: Some(line),
            span: None,
            severity: Severity::Warning,
            category: "stub".to_string(),
            message: msg.to_string(),
            suggestion: None,
            remediation_url: None,
            output: None,
        }
    }

    #[test]
    fn filter_to_new_excludes_baseline() {
        let a = finding("src/a.rs", 1, "todo");
        let b = finding("src/b.rs", 2, "fixme");
        let baseline: HashSet<String> = [fingerprint(&a)].into_iter().collect();
        let findings = vec![a.clone(), b.clone()];
        let new = filter_to_new(&findings, &baseline);
        assert_eq!(new.len(), 1);
        assert_eq!(new[0].path, "src/b.rs");
    }
}
