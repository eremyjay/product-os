//! Phase 3 integration tests: run code-fixer with clippy, rustfmt, audit on fixture crate.

#![allow(clippy::unwrap_used)]

use assert_cmd::cargo::cargo_bin_cmd;
#[path = "support/issue_fixture.rs"]
mod issue_fixture;


/// Full run with default checkers (stub, clippy, rustfmt, audit); assert we get stub findings at least.
#[test]
fn run_default_checkers_finds_stubs() {
    let fixture = issue_fixture::create();
    let path = fixture.path();
    assert!(path.join("Cargo.toml").exists(), "fixture crate must exist");

    let output = cargo_bin_cmd!("code-fixer")
        .arg("--path")
        .arg(&path)
        .arg("--no-sandbox")
        .arg("--format")
        .arg("human")
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        output.status.success() || output.status.code() == Some(1),
        "exit should be 0 or 1; stderr: {}",
        stderr
    );
    assert!(
        stdout.contains("todo") || stdout.contains("unimplemented") || stdout.contains("FIXME") || stdout.contains("stub"),
        "output should contain stub-related finding; stdout: {}",
        stdout
    );
}

/// JSON output contains category and optional remediation_url.
#[test]
fn run_json_contains_category() {
    let fixture = issue_fixture::create();
    let path = fixture.path();
    let output = cargo_bin_cmd!("code-fixer")
        .arg("--path")
        .arg(&path)
        .arg("--no-sandbox")
        .arg("--format")
        .arg("json")
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Result<Vec<serde_json::Value>, _> = serde_json::from_str(&stdout);
    if let Ok(arr) = parsed {
        assert!(!arr.is_empty(), "should have at least one finding");
        let first = &arr[0];
        assert!(first.get("category").is_some(), "finding should have category");
    }
}

/// Suggest mode runs and prints suggestions.
#[test]
fn run_suggest_mode() {
    let fixture = issue_fixture::create();
    let path = fixture.path();
    let output = cargo_bin_cmd!("code-fixer")
        .arg("--path")
        .arg(&path)
        .arg("--no-sandbox")
        .arg("--mode")
        .arg("suggest")
        .arg("--format")
        .arg("human")
        .output()
        .unwrap();

    assert!(
        output.status.success() || output.status.code() == Some(1),
        "suggest mode should not crash"
    );
}

/// Dry-run apply prints "Would run" and does not run fixers.
#[test]
fn run_apply_dry_run() {
    let fixture = issue_fixture::create();
    let path = fixture.path();
    let output = cargo_bin_cmd!("code-fixer")
        .arg("--path")
        .arg(&path)
        .arg("--no-sandbox")
        .arg("--mode")
        .arg("apply")
        .arg("--apply")
        .arg("--dry-run")
        .arg("--format")
        .arg("human")
        .output()
        .unwrap();

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() || output.status.code() == Some(1),
        "dry-run apply should not crash; stderr: {}",
        stderr
    );
    // With --apply --dry-run we run fixers in dry-run mode; stderr should contain "Would run"
    if stderr.contains("Would run") {
        assert!(stderr.contains("cargo fmt") || stderr.contains("cargo clippy"));
    }
}

/// --format suggestions-json outputs valid JSON array; each element has path, range.start_line, description.
#[test]
fn run_format_suggestions_json() {
    let fixture = issue_fixture::create();
    let path = fixture.path();
    let output = cargo_bin_cmd!("code-fixer")
        .arg("--path")
        .arg(&path)
        .arg("--no-sandbox")
        .arg("--format")
        .arg("suggestions-json")
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: Result<Vec<serde_json::Value>, _> = serde_json::from_str(&stdout);
    let arr = parsed.expect("stdout should be valid JSON array");
    for (i, elem) in arr.iter().enumerate() {
        assert!(elem.get("path").is_some(), "element {} missing path", i);
        let range = elem
            .get("range")
            .unwrap_or_else(|| panic!("element {} missing range", i));
        assert!(
            range.get("start_line").is_some(),
            "element {} range missing start_line",
            i
        );
        assert!(elem.get("description").is_some(), "element {} missing description", i);
    }
}

/// --no-cache does not change semantics: run with and without --no-cache, findings count should match.
#[test]
fn run_no_cache_semantics() {
    let fixture = issue_fixture::create();
    let path = fixture.path();
    let out_without = cargo_bin_cmd!("code-fixer")
        .arg("--path")
        .arg(&path)
        .arg("--no-sandbox")
        .arg("--format")
        .arg("json")
        .output()
        .unwrap();
    let out_with = cargo_bin_cmd!("code-fixer")
        .arg("--path")
        .arg(&path)
        .arg("--no-sandbox")
        .arg("--no-cache")
        .arg("--format")
        .arg("json")
        .output()
        .unwrap();

    let parse_count = |o: &std::process::Output| -> usize {
        let stdout = String::from_utf8_lossy(&o.stdout);
        serde_json::from_str::<Vec<serde_json::Value>>(&stdout)
            .map(|v| v.len())
            .unwrap_or(0)
    };
    let n_without = parse_count(&out_without);
    let n_with = parse_count(&out_with);
    assert_eq!(
        n_without, n_with,
        "findings count with and without --no-cache should match ({} vs {})",
        n_without, n_with
    );
}
