#[cfg(feature = "sandbox")]
#[test]
fn sandbox_constructor_warning_uses_stderr_and_preserves_json_report() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='diagnostic-fixture'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    std::fs::write(root.join("src/lib.rs"), "pub fn complete() {}\n").unwrap();
    std::fs::write(
        root.join("sandbox.toml"),
        "[permissions]\nnetwork=true\n[network]\nallow=false\n",
    )
    .unwrap();
    // Keep only the source scanner enabled: no Cargo subprocess or network access.
    let config = format!(
        "[checkers]\nenable=['stub']\n[sandbox]\nenabled=true\nconfig-file={}\n",
        serde_json::to_string(&root.join("sandbox.toml").to_string_lossy()).unwrap()
    );
    std::fs::write(root.join("code-fixer.toml"), config).unwrap();
    let output = assert_cmd::cargo::cargo_bin_cmd!("code-fixer")
        .args([
            "--path",
            root.to_str().unwrap(),
            "--config",
            root.join("code-fixer.toml").to_str().unwrap(),
            "--format",
            "json",
        ])
        .env("RUST_LOG", "warn")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let _: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("stdout must remain a JSON report");
    let diagnostics = String::from_utf8(output.stderr).unwrap();
    assert!(
        diagnostics.contains("product_os.model_sandbox.configuration.permission_conflict"),
        "{diagnostics}"
    );
    assert!(diagnostics.contains("explanation"), "{diagnostics}");
    assert!(
        !diagnostics.contains(root.to_str().unwrap()),
        "private fixture path leaked"
    );
}

fn source_fixture(root: &std::path::Path, cache: &std::path::Path) {
    std::fs::create_dir(root.join("src")).unwrap();
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname='fixture'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    std::fs::write(root.join("src/lib.rs"), "pub fn complete() {}\n").unwrap();
    std::fs::write(
        root.join("code-fixer.toml"),
        format!(
            "cache-dir={}\n[checkers]\nenable=['stub']\n[sandbox]\nenabled=false\n",
            serde_json::to_string(&cache.to_string_lossy()).unwrap()
        ),
    )
    .unwrap();
}

#[test]
fn cache_failure_preserves_report_and_excludes_private_paths() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let cache = root.join("private-cache-file");
    std::fs::write(&cache, "private contents").unwrap();
    source_fixture(root, &cache);
    let output = assert_cmd::cargo::cargo_bin_cmd!("code-fixer")
        .args([
            "--path",
            root.to_str().unwrap(),
            "--config",
            root.join("code-fixer.toml").to_str().unwrap(),
            "--no-sandbox",
            "--format",
            "json",
        ])
        .env("RUST_LOG", "debug")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let _: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let diagnostics = String::from_utf8(output.stderr).unwrap();
    assert!(diagnostics.contains("cache_read_failed"), "{diagnostics}");
    assert!(diagnostics.contains("cache_write_failed"), "{diagnostics}");
    assert!(
        diagnostics.contains("product_os.code_fixer.checker.finished"),
        "{diagnostics}"
    );
    assert!(!diagnostics.contains(root.to_str().unwrap()));
    assert!(!diagnostics.contains("private contents"));
}

#[test]
fn unified_diff_write_failure_returns_error() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    source_fixture(root, &root.join("cache"));
    let blocked = root.join("not-a-directory");
    std::fs::write(&blocked, "private contents").unwrap();
    let output = assert_cmd::cargo::cargo_bin_cmd!("code-fixer")
        .args([
            "--path",
            root.to_str().unwrap(),
            "--config",
            root.join("code-fixer.toml").to_str().unwrap(),
            "--no-sandbox",
            "--mode",
            "suggest",
            "--unified-diff",
            "--output-file",
            blocked.join("report").to_str().unwrap(),
        ])
        .env("RUST_LOG", "warn")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    let diagnostics = String::from_utf8(output.stderr).unwrap();
    assert!(diagnostics.contains("report_write_failed"), "{diagnostics}");
    assert!(!diagnostics.contains(root.to_str().unwrap()));
}

#[test]
fn baseline_parse_and_write_failures_report_safe_causes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    source_fixture(root, &root.join("cache"));
    let baseline = root.join("private-baseline");
    std::fs::write(&baseline, "PRIVATE invalid JSON").unwrap();
    let run = |path: &std::path::Path, update: bool| {
        let mut command = assert_cmd::cargo::cargo_bin_cmd!("code-fixer");
        command.args(["--path", root.to_str().unwrap(), "--config",
            root.join("code-fixer.toml").to_str().unwrap(), "--no-sandbox", "--format", "json"])
            .env("CODE_FIXER_BASELINE", path).env("RUST_LOG", "debug");
        if update { command.arg("--update-baseline"); }
        command.output().unwrap()
    };
    let output = run(&baseline, false);
    assert!(output.status.success());
    let _: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let diagnostics = String::from_utf8(output.stderr).unwrap();
    assert!(diagnostics.contains("baseline_parse_failed"), "{diagnostics}");
    assert!(!diagnostics.contains("PRIVATE invalid JSON"));
    assert!(!diagnostics.contains(root.to_str().unwrap()));

    let directory = root.join("private-directory");
    std::fs::create_dir(&directory).unwrap();
    let output = run(&directory, true);
    assert!(!output.status.success());
    let diagnostics = String::from_utf8(output.stderr).unwrap();
    assert!(diagnostics.contains("baseline_write_failed"), "{diagnostics}");
    assert!(!diagnostics.contains(root.to_str().unwrap()));
}
