use product_os_patchwork::workloom::Workloom;
use product_os_vcs_client::{ClientConfig, Mode};
use std::{fs, process::Command};

fn shim(directory: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_git"))
        .current_dir(directory)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .output()
        .unwrap()
}

#[test]
fn configuration_is_versioned_and_rejects_untrusted_fields() {
    assert_eq!(
        ClientConfig::parse("schema_version = 1\nmode = 'patchwork'")
            .unwrap()
            .mode,
        Mode::Patchwork
    );
    assert!(ClientConfig::parse("schema_version = 2\nmode = 'git'").is_err());
    assert!(
        ClientConfig::parse("schema_version = 1\nmode = 'git'\nexecutable = '/tmp/evil'").is_err()
    );
    assert!(
        ClientConfig::parse("schema_version = 1\nmode = 'dual'\nauthority = 'patchwork'").is_err()
    );
}

#[test]
fn patchwork_commands_use_native_storage() {
    let directory = tempfile::tempdir().unwrap();
    let loom = Workloom::initialize(directory.path()).unwrap();
    fs::write(
        directory.path().join(".patchwork-client.toml"),
        "schema_version = 1\nmode = 'patchwork'\n",
    )
    .unwrap();
    fs::write(directory.path().join("file.txt"), "hello\n").unwrap();
    let output = shim(directory.path(), &["add", "file.txt"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = shim(directory.path(), &["commit", "-m", "first"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(loom.status().unwrap().thread_revision.is_some());
    assert!(!directory.path().join(".git").exists());
    let log = shim(directory.path(), &["log", "--oneline", "-n", "1"]);
    assert!(log.status.success());
    assert!(String::from_utf8_lossy(&log.stdout).contains("first"));
    let unsupported = shim(directory.path(), &["reset", "--hard"]);
    assert!(!unsupported.status.success());
    assert!(loom.status().unwrap().thread_revision.is_some());
}

#[test]
fn directory_overrides_and_dual_rejection() {
    let directory = tempfile::tempdir().unwrap();
    fs::write(
        directory.path().join(".patchwork-client.toml"),
        "schema_version = 1\nmode = 'dual'\n",
    )
    .unwrap();
    let nested = directory.path().join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(
        nested.join(".patchwork-client.toml"),
        "schema_version = 1\nmode = 'git'\n",
    )
    .unwrap();
    let output = shim(directory.path(), &["-C", "nested", "--version"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let output = shim(directory.path(), &["add", "."]);
    assert!(!output.status.success());
    assert!(!directory.path().join(".git").exists());
    assert!(!directory.path().join(".patchwork").exists());
}

#[test]
fn explicit_git_directory_selects_its_configuration() {
    let directory = tempfile::tempdir().unwrap();
    let repo = directory.path().join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    fs::write(
        repo.join(".patchwork-client.toml"),
        "schema_version = 1\nmode = 'dual'\n",
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_vcs-client"))
        .current_dir(directory.path())
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .args(["explain", "."])
        .output()
        .unwrap();
    assert!(output.status.success());
    let output = Command::new(env!("CARGO_BIN_EXE_git"))
        .current_dir(directory.path())
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .arg(format!("--git-dir={}", repo.join(".git").display()))
        .args(["status"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("dual mode supports only -C"));
}

#[cfg(unix)]
#[test]
fn unconfigured_passthrough_preserves_arguments_and_exit_code() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let fake_git = directory.path().join("real-git");
    fs::write(&fake_git, "#!/bin/sh\nprintf '%s\\n' \"$@\"\nexit 17\n").unwrap();
    fs::set_permissions(&fake_git, fs::Permissions::from_mode(0o755)).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_git"))
        .current_dir(directory.path())
        .env("PRODUCT_OS_VCS_REAL_GIT", fake_git)
        .args(["some-alias", "a b", "--", "-x"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(17));
    assert_eq!(output.stdout, b"some-alias\na b\n--\n-x\n");
    assert!(output.stderr.is_empty());
}

#[cfg(unix)]
#[test]
fn passthrough_preserves_streams_signals_and_rejects_self_recursion() {
    use std::io::Write;
    use std::os::unix::{fs::PermissionsExt, process::ExitStatusExt};
    use std::process::Stdio;

    let directory = tempfile::tempdir().unwrap();
    let fake_git = directory.path().join("real-git");
    fs::write(&fake_git, "#!/bin/sh\ncat\nprintf diagnostic >&2\nexit 7\n").unwrap();
    fs::set_permissions(&fake_git, fs::Permissions::from_mode(0o755)).unwrap();
    let shim = env!("CARGO_BIN_EXE_git");
    let mut child = Command::new(shim)
        .current_dir(directory.path())
        .env("PRODUCT_OS_VCS_REAL_GIT", &fake_git)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"input\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(7));
    assert_eq!(output.stdout, b"input\n");
    assert_eq!(output.stderr, b"diagnostic");

    fs::write(&fake_git, "#!/bin/sh\nkill -TERM $$\n").unwrap();
    let status = Command::new(shim)
        .current_dir(directory.path())
        .env("PRODUCT_OS_VCS_REAL_GIT", &fake_git)
        .status()
        .unwrap();
    assert_eq!(status.signal(), Some(15));
    let output = Command::new(shim)
        .current_dir(directory.path())
        .env("PRODUCT_OS_VCS_REAL_GIT", shim)
        .arg("status")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("different executable"));
}

#[cfg(unix)]
#[test]
fn installation_never_replaces_or_removes_unowned_files() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("bin");
    let manager = env!("CARGO_BIN_EXE_vcs-client");
    let invoke = |action: &str| {
        Command::new(manager)
            .args([action, "--directory"])
            .arg(&destination)
            .output()
            .unwrap()
    };
    assert!(invoke("install").status.success());
    assert!(fs::symlink_metadata(destination.join("git"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert!(!invoke("install").status.success());
    fs::remove_file(destination.join("git")).unwrap();
    fs::write(destination.join("git"), "user file").unwrap();
    assert!(!invoke("uninstall").status.success());
    assert_eq!(
        fs::read_to_string(destination.join("git")).unwrap(),
        "user file"
    );
    fs::remove_file(destination.join("git")).unwrap();
    assert!(invoke("uninstall").status.success());
    assert!(!destination.join("vcs-client").exists());
}
