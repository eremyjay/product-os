use std::{fs, path::Path, process::Command};

fn explain(cwd: &Path, args: &[&str], env: &[(&str, &Path)]) -> serde_json::Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vcs-client"));
    command.current_dir(cwd).arg("explain");
    // The CLI accepts a directory; use the shim for Git global option tests.
    assert!(args.len() <= 1);
    command.args(args);
    command
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("PRODUCT_OS_VCS_MODE")
        .env_remove("GIT_CEILING_DIRECTORIES")
        .env("PRODUCT_OS_VCS_CONFIG", cwd.join("user.toml"));
    for (key, value) in env {
        command.env(key, value);
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn write_config(path: &Path, mode: &str) {
    fs::create_dir_all(path).unwrap();
    fs::write(
        path.join(".patchwork-client.toml"),
        format!("schema_version = 1\nmode = '{mode}'\n"),
    )
    .unwrap();
}

fn git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(cwd)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[test]
fn trusted_rules_override_repository_and_symlinks_resolve() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write_config(&root.join("repo"), "dual");
    write_config(&root.join("repo/nested"), "patchwork");
    fs::write(root.join("user.toml"), format!(
        "schema_version = 1\n[[directories]]\npath = {:?}\n[directories.client]\nschema_version = 1\nmode = 'git'\n[[directories]]\npath = {:?}\n[directories.client]\nschema_version = 1\nmode = 'dual'\n",
        root.join("repo").canonicalize().unwrap(), root.join("repo/nested").canonicalize().unwrap())).unwrap();
    assert_eq!(explain(root, &["repo"], &[])["mode"], "git");
    assert_eq!(explain(root, &["repo/nested"], &[])["mode"], "dual");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.join("repo/nested"), root.join("link")).unwrap();
        assert_eq!(explain(root, &["link"], &[])["mode"], "dual");
    }
}

#[test]
fn git_dirs_worktrees_bare_and_missing_destinations_are_routed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("user.toml"), "schema_version = 1\n").unwrap();
    let repo = root.join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    git(
        &repo,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.test",
            "commit",
            "--allow-empty",
            "-qm",
            "initial",
        ],
    );
    let linked = root.join("linked");
    git(
        &repo,
        &["worktree", "add", "--detach", linked.to_str().unwrap()],
    );
    write_config(&linked, "dual");
    let gitdir = std::path::PathBuf::from(git(&linked, &["rev-parse", "--absolute-git-dir"]));
    let out = Command::new(env!("CARGO_BIN_EXE_git"))
        .current_dir(root)
        .env("PRODUCT_OS_VCS_CONFIG", root.join("user.toml"))
        .env_remove("PRODUCT_OS_VCS_MODE")
        .env("GIT_DIR", &gitdir)
        .args(["status"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("GIT_DIR is unsupported"));
    let bare = root.join("bare");
    fs::create_dir(&bare).unwrap();
    git(&bare, &["init", "--bare", "-q"]);
    write_config(&bare, "dual");
    let out = Command::new(env!("CARGO_BIN_EXE_git"))
        .current_dir(root)
        .env("PRODUCT_OS_VCS_CONFIG", root.join("user.toml"))
        .env_remove("PRODUCT_OS_VCS_MODE")
        .args(["--bare", "-C", bare.to_str().unwrap(), "status"])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&out.stderr).contains("dual mode supports only -C"));
    write_config(&root.join("destination"), "dual");
    for (args, success) in [
        (vec!["init", "destination/new"], true),
        (vec!["clone", "somewhere", "destination/missing"], false),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_git"))
            .current_dir(root)
            .env("PRODUCT_OS_VCS_CONFIG", root.join("user.toml"))
            .env_remove("PRODUCT_OS_VCS_MODE")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(
            out.status.success(),
            success,
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    assert!(root.join("destination/new/.git").is_dir());
    assert!(root
        .join("destination/new/.patchwork/format.json")
        .is_file());
    assert_eq!(explain(root, &["destination/new"], &[])["mode"], "dual");
    assert!(!root.join("destination/missing").exists());
}

#[test]
fn hostile_configuration_and_invalid_overrides_fail_closed() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("user.toml"), "schema_version = 1\n").unwrap();
    fs::write(
        root.join(".patchwork-client.toml"),
        "schema_version = 1\nmode = 'git'\nexecutable = '/tmp/evil'\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_git"))
        .current_dir(root)
        .env("PRODUCT_OS_VCS_CONFIG", root.join("user.toml"))
        .env_remove("PRODUCT_OS_VCS_MODE")
        .args(["status"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unknown field"));
    write_config(root, "dual");
    let explain = |mode| {
        Command::new(env!("CARGO_BIN_EXE_vcs-client"))
            .current_dir(root)
            .env("PRODUCT_OS_VCS_CONFIG", root.join("user.toml"))
            .env("PRODUCT_OS_VCS_MODE", mode)
            .args(["explain"])
            .output()
            .unwrap()
    };
    let valid = explain("git");
    assert!(valid.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&valid.stdout).unwrap()["mode"],
        "git"
    );
    assert!(!explain("invalid").status.success());
}

#[test]
fn conflicting_git_directory_and_worktree_are_rejected() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("user.toml"), "schema_version = 1\n").unwrap();
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    write_config(&repo, "dual");
    let other = root.join("other");
    write_config(&other, "git");
    let out = Command::new(env!("CARGO_BIN_EXE_git"))
        .current_dir(root)
        .env("PRODUCT_OS_VCS_CONFIG", root.join("user.toml"))
        .env_remove("PRODUCT_OS_VCS_MODE")
        .arg(format!("--git-dir={}", repo.join(".git").display()))
        .arg(format!("--work-tree={}", other.display()))
        .arg("status")
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("ambiguous request"));
}
