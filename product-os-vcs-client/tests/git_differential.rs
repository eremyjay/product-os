use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(binary: &Path, cwd: &Path, args: &[&str]) -> Output {
    let config = cwd
        .ancestors()
        .map(|p| p.join("user-config.toml"))
        .find(|p| p.is_file())
        .unwrap();
    Command::new(binary)
        .current_dir(cwd)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("PRODUCT_OS_VCS_MODE")
        .env_remove("PRODUCT_OS_VCS_REAL_GIT")
        .env("PRODUCT_OS_VCS_CONFIG", config)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap()
}

fn same(left: Output, right: Output) {
    assert_eq!(left.status.code(), right.status.code());
    assert_eq!(left.stdout, right.stdout);
    assert_eq!(left.stderr, right.stderr);
}

#[test]
fn git_only_matches_real_git_for_repository_and_alias_commands() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("user-config.toml"), "schema_version = 1\n").unwrap();
    let real = product_os_vcs_client::real_git().unwrap();
    let shim = Path::new(env!("CARGO_BIN_EXE_git"));
    let repo = root.join("repo");
    fs::create_dir(&repo).unwrap();
    assert!(run(shim, root, &["init", "-q", "repo"]).status.success());
    same(
        run(shim, root, &["init", "--unknown-future-option"]),
        run(&real, root, &["init", "--unknown-future-option"]),
    );
    fs::write(repo.join("file.txt"), "first\n").unwrap();
    for args in [
        vec!["status", "--porcelain=v2", "-z"],
        vec!["-c", "alias.teststatus=status --short", "teststatus"],
        vec!["rev-parse", "--show-toplevel"],
    ] {
        same(run(shim, &repo, &args), run(&real, &repo, &args));
    }
    assert!(run(shim, &repo, &["add", "file.txt"]).status.success());
    assert!(run(
        shim,
        &repo,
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
    fs::write(repo.join("file.txt"), "second\n").unwrap();
    for args in [
        vec!["diff", "--no-ext-diff"],
        vec!["log", "-1", "--format=%H %s"],
        vec!["status", "--porcelain"],
    ] {
        same(run(shim, &repo, &args), run(&real, &repo, &args));
    }
}

#[test]
fn dual_rejects_aliases_and_external_commands_before_execution() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("user-config.toml"), "schema_version = 1\n").unwrap();
    fs::write(
        root.join(".patchwork-client.toml"),
        "schema_version = 1\nmode = 'dual'\n",
    )
    .unwrap();
    let shim = Path::new(env!("CARGO_BIN_EXE_git"));
    let output = run(
        shim,
        root,
        &["-c", "alias.danger=!touch executed", "danger"],
    );
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(!root.join("executed").exists());
}

#[cfg(unix)]
#[test]
fn passthrough_preserves_non_utf8_arguments() {
    use std::os::unix::{ffi::OsStringExt, fs::PermissionsExt};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let fake = root.join("real-git");
    fs::write(&fake, "#!/bin/sh\nprintf '%s' \"$1\"\n").unwrap();
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).unwrap();
    let bytes = vec![b'x', 0xff, b'y'];
    let output = Command::new(env!("CARGO_BIN_EXE_git"))
        .current_dir(root)
        .env("PRODUCT_OS_VCS_REAL_GIT", fake)
        .env_remove("PRODUCT_OS_VCS_MODE")
        .env_remove("PRODUCT_OS_VCS_CONFIG")
        .arg(std::ffi::OsString::from_vec(bytes.clone()))
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, bytes);
}
