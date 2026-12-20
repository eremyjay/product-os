//! Integration tests: run code-fixer binary with and without sandbox on fixture crate.

#![allow(clippy::unwrap_used)]

use assert_cmd::cargo::cargo_bin_cmd;
use std::path::PathBuf;

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/crate-with-issues")
}

/// Run code-fixer with --no-sandbox on fixture crate; assert stub findings in output.
#[test]
fn run_no_sandbox_finds_stubs() {
    let path = fixture_path();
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

/// Run code-fixer without --no-sandbox (sandbox when feature enabled); same stub assertions.
#[test]
fn run_with_sandbox_or_fallback_finds_stubs() {
    let path = fixture_path();
    assert!(path.join("Cargo.toml").exists(), "fixture crate must exist");

    let output = cargo_bin_cmd!("code-fixer")
        .arg("--path")
        .arg(&path)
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
