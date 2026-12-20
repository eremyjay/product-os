//! In-process stub detector: todo!, unimplemented!, unreachable!; optional // TODO, // FIXME, // STUB.

use crate::config::Config;
use crate::finding::{Finding, Severity};
use std::fs;
use std::path::Path;

/// Walk .rs files under crate_root; skip paths matching config exclude. Push findings.
pub fn scan_stubs(
    crate_root: &Path,
    config: &Config,
) -> Result<Vec<Finding>, Box<dyn std::error::Error + Send + Sync>> {
    let mut findings = Vec::new();
    walk_rs(crate_root, crate_root, config, &mut findings)?;
    Ok(findings)
}

fn walk_rs(
    base: &Path,
    dir: &Path,
    config: &Config,
    findings: &mut Vec<Finding>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let entries = fs::read_dir(dir).map_err(|e| format!("read_dir {:?}: {}", dir, e))?;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();

        if path.is_dir() {
            if name_str == "target" || name_str == "out" || name_str.starts_with('.') {
                continue;
            }
            if config.is_excluded(&path) {
                continue;
            }
            walk_rs(base, &path, config, findings)?;
            continue;
        }

        if !name_str.ends_with(".rs") {
            continue;
        }
        if config.is_excluded(&path) {
            continue;
        }

        let content = fs::read_to_string(&path).map_err(|e| format!("read {:?}: {}", path, e))?;
        let rel = path.strip_prefix(base).unwrap_or(&path);
        let rel_str = rel.to_string_lossy().replace('\\', "/");

        scan_rust_macros(&content, &rel_str, config.stub_severity, findings);
        if config.stub_scan_comments {
            scan_comment_stubs(&content, &rel_str, config.stub_severity, findings);
        }
    }
    Ok(())
}

/// Match todo!(), unimplemented!(), unreachable!()
fn scan_rust_macros(
    content: &str,
    path: &str,
    severity: Severity,
    findings: &mut Vec<Finding>,
) {
    let macros = ["todo!", "unimplemented!", "unreachable!"];
    for (line_num, line) in content.lines().enumerate() {
        let line_num = (line_num + 1) as u32;
        for macro_name in &macros {
            if line.contains(macro_name) {
                findings.push(Finding {
                    path: path.to_string(),
                    line: Some(line_num),
                    span: None,
                    severity,
                    category: "stub".to_string(),
                    message: format!("{} macro", macro_name.trim_end_matches('!')),
                    suggestion: None,
                    remediation_url: None,
                    output: None,
                });
            }
        }
    }
}

/// Match // TODO, // FIXME, // STUB (optional comment scan).
fn scan_comment_stubs(
    content: &str,
    path: &str,
    severity: Severity,
    findings: &mut Vec<Finding>,
) {
    let markers = ["// TODO", "// FIXME", "// STUB"];
    for (line_num, line) in content.lines().enumerate() {
        let line_num = (line_num + 1) as u32;
        let trimmed = line.trim();
        for marker in &markers {
            if let Some(rest) = trimmed.strip_prefix(marker) {
                let rest = rest.trim_start_matches([' ', ':']);
                let message = if rest.is_empty() {
                    format!("comment {}", marker.trim_start_matches('/').trim())
                } else {
                    format!("{}: {}", marker.trim_start_matches('/').trim(), rest)
                };
                findings.push(Finding {
                    path: path.to_string(),
                    line: Some(line_num),
                    span: None,
                    severity,
                    category: "stub".to_string(),
                    message,
                    suggestion: None,
                    remediation_url: None,
                    output: None,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_crate_with_rs(content: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().to_path_buf();
        fs::write(
            path.join("Cargo.toml"),
            "[package]\nname = \"test\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        fs::write(path.join("lib.rs"), content).unwrap();
        (dir, path)
    }

    #[test]
    fn stub_detects_todo_macro() {
        let (_guard, path) = temp_crate_with_rs(
            r#"
            fn main() {
                todo!("not yet");
            }
        "#,
        );
        let config = Config {
            path: path.clone(),
            ..Default::default()
        };
        let root = config.resolve_crate_root().unwrap();
        let findings = scan_stubs(&root, &config).unwrap();
        assert!(!findings.is_empty(), "should find todo! macro");
        let stub = findings.iter().find(|f| f.message.contains("todo")).unwrap();
        assert_eq!(stub.category, "stub");
        assert!(stub.line.is_some());
    }

    #[test]
    fn stub_detects_fixme_comment_when_scan_comments_enabled() {
        let (_guard, path) = temp_crate_with_rs(
            r#"
            // FIXME: remove this
            fn main() {}
        "#,
        );
        let config = Config {
            path: path.clone(),
            stub_scan_comments: true,
            ..Default::default()
        };
        let root = config.resolve_crate_root().unwrap();
        let findings = scan_stubs(&root, &config).unwrap();
        let fixme = findings
            .iter()
            .find(|f| f.message.contains("FIXME"))
            .unwrap();
        assert_eq!(fixme.category, "stub");
    }

    #[test]
    fn excluded_path_skipped() {
        let (_guard, path) = temp_crate_with_rs("fn f() {}");
        let config = Config {
            path: path.clone(),
            exclude: vec!["lib.rs".to_string()],
            ..Default::default()
        };
        let root = config.resolve_crate_root().unwrap();
        let findings = scan_stubs(&root, &config).unwrap();
        assert!(
            findings.is_empty(),
            "excluded file should not be scanned"
        );
    }
}
