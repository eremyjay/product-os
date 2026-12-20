use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn shim(cwd: &Path, args: &[&str]) -> Output {
    shim_with_fault(cwd, args, None)
}

fn shim_with_fault(cwd: &Path, args: &[&str], fault: Option<&str>) -> Output {
    let config = cwd
        .ancestors()
        .map(|p| p.join("user-config.toml"))
        .find(|p| p.is_file())
        .unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_git"));
    command
        .current_dir(cwd)
        .args(args)
        .env("PRODUCT_OS_VCS_MODE", "patchwork")
        .env("PRODUCT_OS_VCS_CONFIG", config)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("PATCHWORK_IO_FAIL_AT")
        .env_remove("PATCHWORK_IO_FAIL_KIND");
    if let Some(fault) = fault {
        command
            .env("PATCHWORK_IO_FAIL_AT", fault)
            .env("PATCHWORK_IO_FAIL_KIND", "storage-full");
    }
    command.output().unwrap()
}

fn success(cwd: &Path, args: &[&str]) -> Output {
    let out = shim(cwd, args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn git(cwd: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .current_dir(cwd)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap()
}

fn same(left: Output, right: Output) {
    assert_eq!(
        left.status.code(),
        right.status.code(),
        "{:?} {:?}",
        left.stderr,
        right.stderr
    );
    assert_eq!(left.stdout, right.stdout);
    assert_eq!(left.stderr, right.stderr);
}

#[test]
fn local_initialization_clone_and_branch_switch_are_safe() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("user-config.toml"), "schema_version = 1\n").unwrap();
    success(root, &["init", "source"]);
    let source = root.join("source");
    fs::write(source.join("tracked.txt"), "first\n").unwrap();
    success(&source, &["add", "."]);
    success(&source, &["commit", "-m", "first"]);
    success(&source, &["branch", "feature"]);
    success(&source, &["switch", "feature"]);
    assert_eq!(
        success(&source, &["branch", "--show-current"]).stdout,
        b"feature\n"
    );
    fs::write(source.join("tracked.txt"), "feature\n").unwrap();
    success(&source, &["add", "tracked.txt"]);
    success(&source, &["commit", "-m", "feature"]);
    fs::write(source.join("untracked.txt"), "not cloned\n").unwrap();
    fs::write(source.join("tracked.txt"), "pending\n").unwrap();
    success(&source, &["add", "tracked.txt"]);
    let cloned = success(root, &["clone", "source", "copy"]);
    assert!(cloned.stdout.is_empty());
    assert!(String::from_utf8_lossy(&cloned.stderr).contains("Cloned Patchwork"));
    let copy = root.join("copy");
    assert_eq!(
        fs::read_to_string(copy.join("tracked.txt")).unwrap(),
        "feature\n"
    );
    assert!(!copy.join("untracked.txt").exists());
    assert!(!copy.join(".git").exists());
    assert_eq!(
        success(&copy, &["branch", "--show-current"]).stdout,
        b"feature\n"
    );
    assert!(
        String::from_utf8_lossy(&success(&copy, &["log", "--oneline", "-n", "2"]).stdout)
            .contains("feature")
    );
    let failed = shim(&source, &["switch", "weft"]);
    assert!(!failed.status.success());
    assert_eq!(
        fs::read_to_string(source.join("tracked.txt")).unwrap(),
        "pending\n"
    );
    assert!(!shim(root, &["clone", "source", "copy"]).status.success());
    assert_eq!(
        fs::read_to_string(copy.join("tracked.txt")).unwrap(),
        "feature\n"
    );
    assert!(!shim(root, &["clone", "missing", "absent"]).status.success());
    assert!(!root.join("absent").exists());
    assert!(!shim(root, &["init", "source"]).status.success());
    assert!(source.join(".patchwork/format.json").is_file());
    assert!(!fs::read_dir(root).unwrap().any(|e| e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".patchwork-clone-")));
}

#[test]
fn native_short_status_diff_and_exit_codes_match_git_for_supported_forms() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("user-config.toml"), "schema_version = 1\n").unwrap();
    let native = root.join("native");
    let real = root.join("real");
    fs::create_dir(&native).unwrap();
    fs::create_dir(&real).unwrap();
    success(&native, &["init", "-q"]);
    assert!(git(&real, &["init", "-q", "-b", "weft"]).status.success());
    for args in [vec!["status", "-sb"], vec!["status", "-z", "-b"]] {
        same(shim(&native, &args), git(&real, &args));
    }
    for path in [&native, &real] {
        fs::write(path.join("file.txt"), "one\n").unwrap();
    }
    success(&native, &["add", "file.txt"]);
    assert!(git(&real, &["add", "file.txt"]).status.success());
    for args in [
        vec!["status", "--porcelain=v1"],
        vec!["status", "-z", "-uall"],
        vec!["diff", "--cached"],
        vec!["diff", "--cached", "--name-only"],
        vec!["diff", "--cached", "--quiet"],
    ] {
        same(shim(&native, &args), git(&real, &args));
    }
    success(&native, &["commit", "-m", "initial"]);
    assert!(git(
        &real,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.test",
            "commit",
            "-qm",
            "initial"
        ]
    )
    .status
    .success());
    for path in [&native, &real] {
        fs::write(path.join("file.txt"), "two\n").unwrap();
        fs::create_dir(path.join("dir")).unwrap();
        fs::write(path.join("dir/new.txt"), "untracked\n").unwrap();
    }
    for args in [
        vec!["status", "--short"],
        vec!["status", "--porcelain=v1", "--untracked-files=all"],
        vec!["status", "-sb", "-uno"],
        vec!["diff"],
        vec!["diff", "--name-only"],
        vec!["diff", "--exit-code"],
        vec!["diff", "--quiet"],
    ] {
        same(shim(&native, &args), git(&real, &args));
    }
    success(&native, &["add", "dir"]);
    assert!(git(&real, &["add", "dir"]).status.success());
    same(
        shim(&native, &["status", "--porcelain"]),
        git(&real, &["status", "--porcelain"]),
    );
    success(&native, &["restore", "--staged", "--", "dir/new.txt"]);
    assert!(git(&real, &["restore", "--staged", "--", "dir/new.txt"])
        .status
        .success());
    same(
        shim(&native, &["status", "--porcelain"]),
        git(&real, &["status", "--porcelain"]),
    );
    success(&native, &["add", "-A"]);
    assert!(git(&real, &["add", "-A"]).status.success());
    same(
        shim(&native, &["status", "--porcelain"]),
        git(&real, &["status", "--porcelain"]),
    );
    success(&native, &["commit", "-m", "second"]);
    assert!(git(
        &real,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.test",
            "commit",
            "-qm",
            "second"
        ]
    )
    .status
    .success());
    for path in [&native, &real] {
        fs::remove_file(path.join("file.txt")).unwrap();
    }
    for args in [
        vec!["status", "--porcelain"],
        vec!["diff"],
        vec!["diff", "--name-only"],
    ] {
        same(shim(&native, &args), git(&real, &args));
    }
    success(&native, &["add", "file.txt"]);
    assert!(git(&real, &["add", "file.txt"]).status.success());
    for args in [vec!["status", "--porcelain"], vec!["diff", "--cached"]] {
        same(shim(&native, &args), git(&real, &args));
    }
    success(&native, &["reset", "HEAD", "--", "file.txt"]);
    assert!(git(&real, &["reset", "HEAD", "--", "file.txt"])
        .status
        .success());
    same(
        shim(&native, &["status", "--porcelain"]),
        git(&real, &["status", "--porcelain"]),
    );
}

#[test]
fn unsupported_native_forms_fail_before_mutation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("user-config.toml"), "schema_version = 1\n").unwrap();
    success(root, &["init", "repo"]);
    let repo = root.join("repo");
    fs::write(repo.join("file"), "content").unwrap();
    for args in [
        vec!["add", "*.txt"],
        vec!["commit", "--amend"],
        vec!["reset", "--hard"],
        vec!["switch", "-c", "new"],
        vec!["diff", "--word-diff"],
        vec!["clone", "ssh://host/repo", "bad"],
    ] {
        assert!(!shim(&repo, &args).status.success(), "{args:?}");
    }
    assert!(!repo.join("bad").exists());
    assert!(
        String::from_utf8_lossy(&success(&repo, &["status", "--porcelain"]).stdout)
            .contains("?? file")
    );
}

#[test]
fn initialization_and_clone_fail_closed_on_storage_errors() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("user-config.toml"), "schema_version = 1\n").unwrap();
    let existing = root.join("existing");
    fs::create_dir(&existing).unwrap();
    fs::write(existing.join("sentinel"), "keep").unwrap();
    let failed = shim_with_fault(root, &["init", "existing"], Some("repository-format-write"));
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("storage-full"));
    assert!(!existing.join(".patchwork").exists());
    assert_eq!(
        fs::read_to_string(existing.join("sentinel")).unwrap(),
        "keep"
    );

    success(root, &["init", "source"]);
    let source = root.join("source");
    fs::write(source.join("file"), "committed\n").unwrap();
    success(&source, &["add", "file"]);
    success(&source, &["commit", "-m", "initial"]);
    let failed = shim_with_fault(
        root,
        &["clone", "source", "copy"],
        Some("thread-exchange-receive-intent-write"),
    );
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("storage-full"));
    assert!(!root.join("copy").exists());
    assert_eq!(
        fs::read_to_string(source.join("file")).unwrap(),
        "committed\n"
    );
    assert!(!fs::read_dir(root).unwrap().any(|e| {
        let name = e.unwrap().file_name();
        let name = name.to_string_lossy();
        name.starts_with(".patchwork-clone-") || name.starts_with(".patchwork-init-")
    }));
}

#[test]
fn creation_uses_destination_directory_policy() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let native = root.join("native");
    let git_dir = root.join("git");
    fs::create_dir(&native).unwrap();
    fs::create_dir(&git_dir).unwrap();
    let config = root.join("user-config.toml");
    fs::write(&config, format!(
        "schema_version = 1\n[[directories]]\npath = {:?}\n[directories.client]\nschema_version = 1\nmode = \"patchwork\"\n[[directories]]\npath = {:?}\n[directories.client]\nschema_version = 1\nmode = \"git\"\n",
        native.to_str().unwrap(), git_dir.to_str().unwrap()
    )).unwrap();
    let run = |cwd: &Path, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_git"))
            .current_dir(cwd)
            .args(args)
            .env_remove("PRODUCT_OS_VCS_MODE")
            .env("PRODUCT_OS_VCS_CONFIG", &config)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .unwrap()
    };
    for (parent, name) in [(&native, "repo"), (&git_dir, "repo")] {
        let out = run(root, &["init", parent.join(name).to_str().unwrap()]);
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(native.join("repo/.patchwork/format.json").is_file());
    assert!(!native.join("repo/.git").exists());
    assert!(git_dir.join("repo/.git").is_dir());
    assert!(!git_dir.join("repo/.patchwork").exists());
    fs::write(native.join("repo/file"), "hello\n").unwrap();
    success(&native.join("repo"), &["add", "file"]);
    success(&native.join("repo"), &["commit", "-m", "initial"]);
    let out = run(
        &git_dir,
        &[
            "clone",
            native.join("repo").to_str().unwrap(),
            native.join("copy").to_str().unwrap(),
        ],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(native.join("copy/.patchwork/format.json").is_file());
    assert_eq!(
        fs::read_to_string(native.join("copy/file")).unwrap(),
        "hello\n"
    );
}
