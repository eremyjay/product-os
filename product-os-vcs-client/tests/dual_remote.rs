#![cfg(unix)]
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::OnceLock,
};

fn git() -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|p| p.join("git"))
        .find(|p| p.is_file())
        .unwrap()
        .canonicalize()
        .unwrap()
}
fn native() -> &'static PathBuf {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    BINARY.get_or_init(|| {
        if let Some(path) = std::env::var_os("PRODUCT_OS_TEST_PATCHWORK") {
            return PathBuf::from(path)
                .canonicalize()
                .expect("test Patchwork binary");
        }
        let target = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let install = target.join("patchwork-test-install-0.1.2");
        let out = Command::new(env!("CARGO"))
            .args([
                "install",
                "--profile",
                "release",
                "--offline",
                "--locked",
                "--version",
                "=0.1.2",
                "--root",
            ])
            .arg(&install)
            .arg("product-os-patchwork")
            .output()
            .expect("install published Patchwork test binary");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        install.join("bin/patchwork")
    })
}
fn ok(out: Output) -> Output {
    assert!(
        out.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}
fn real(root: &Path, args: &[&str]) -> Output {
    Command::new(git())
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .output()
        .unwrap()
}
fn client(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_vcs-client"))
        .current_dir(root)
        .args(args)
        .env("PRODUCT_OS_VCS_REAL_GIT", git())
        .output()
        .unwrap()
}
fn bootstrap(root: &Path) {
    let p = ok(client(root, &["bootstrap"]));
    let v: serde_json::Value = serde_json::from_slice(&p.stdout).unwrap();
    ok(client(
        root,
        &[
            "bootstrap",
            "--apply",
            "--expect",
            v["preview"]["source_state_id"].as_str().unwrap(),
        ],
    ));
}
fn shim(root: &Path, args: &[&str], bin: &Path, allowed: &Path, lost: &Path) -> Output {
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    Command::new(env!("CARGO_BIN_EXE_git"))
        .current_dir(root)
        .args(args)
        .env("PRODUCT_OS_VCS_MODE", "dual")
        .env("PRODUCT_OS_VCS_REAL_GIT", git())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("PATH", path)
        .env("PATCHWORK_EXCHANGE_ROOT", allowed)
        .env("TEST_PATCHWORK", native())
        .env("TEST_LOST_ACK", lost)
        .output()
        .unwrap()
}
fn peer(root: &Path) {
    ok(Command::new(native())
        .current_dir(root)
        .args([
            "thread",
            "exchange",
            "peer",
            "add",
            "origin",
            "--to",
            "test-endpoint",
            "--repository",
            "demo",
        ])
        .output()
        .unwrap());
}
fn config(root: &Path) {
    fs::write(root.join(".patchwork-client.toml"), "schema_version = 1\nmode = \"dual\"\nauthority = \"git\"\n[git]\nremote = \"origin\"\n[patchwork]\npeer = \"origin\"\n[dual]\npublish = \"both\"\n").unwrap();
}
fn commit(root: &Path, msg: &str, bin: &Path, allowed: &Path, lost: &Path) {
    fs::write(root.join("file"), msg).unwrap();
    ok(shim(root, &["add", "file"], bin, allowed, lost));
    ok(shim(root, &["commit", "-m", msg], bin, allowed, lost));
}
fn oid(root: &Path) -> String {
    String::from_utf8(ok(real(root, &["rev-parse", "HEAD"])).stdout)
        .unwrap()
        .trim()
        .into()
}

#[test]
fn coordinated_remote_round_trip_partial_and_lost_ack() {
    let _ = native();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("source");
    let allowed = tmp.path().join("allowed");
    let server = allowed.join("demo");
    let bare = tmp.path().join("git-remote");
    let writer = tmp.path().join("writer");
    let bin = tmp.path().join("bin");
    let lost = tmp.path().join("lose-ack");
    for p in [&root, &server, &bare, &bin] {
        fs::create_dir_all(p).unwrap();
    }
    fs::write(bin.join("ssh"), r#"#!/usr/bin/env python3
import os, sys, json, subprocess
data = sys.stdin.buffer.read()
size = int.from_bytes(data[:4], 'big')
try: request = json.loads(data[4:4+size])
except Exception: request = {}
result = subprocess.run([os.environ['TEST_PATCHWORK'], 'thread', 'exchange', 'serve'], input=data, stdout=subprocess.PIPE)
if request.get('operation') == 'publish' and os.path.exists(os.environ['TEST_LOST_ACK']):
    os.unlink(os.environ['TEST_LOST_ACK'])
    sys.exit(1)
sys.stdout.buffer.write(result.stdout)
sys.exit(result.returncode)
"#).unwrap();
    fs::set_permissions(bin.join("ssh"), fs::Permissions::from_mode(0o755)).unwrap();
    ok(real(&root, &["init", "-q", "-b", "main"]));
    ok(real(&root, &["config", "user.name", "Test"]));
    ok(real(&root, &["config", "user.email", "test@example.test"]));
    fs::write(root.join("file"), "initial").unwrap();
    ok(real(&root, &["add", "file"]));
    ok(real(&root, &["commit", "-qm", "initial"]));
    ok(real(&bare, &["init", "--bare", "-q", "-b", "main"]));
    ok(real(
        &root,
        &["remote", "add", "origin", bare.to_str().unwrap()],
    ));
    ok(real(&root, &["push", "-q", "origin", "main"]));
    ok(real(
        tmp.path(),
        &[
            "clone",
            "-q",
            root.to_str().unwrap(),
            server.to_str().unwrap(),
        ],
    ));
    bootstrap(&root);
    bootstrap(&server);
    config(&root);
    peer(&root);

    // Selecting one destination does not require configuring the other.
    fs::write(
        root.join(".patchwork-client.toml"),
        "schema_version = 1\nmode = 'dual'\n[git]\nremote = 'origin'\n[dual]\npublish = 'git'\n",
    )
    .unwrap();
    ok(shim(&root, &["push", "origin"], &bin, &allowed, &lost));
    fs::write(root.join(".patchwork-client.toml"), "schema_version = 1\nmode = 'dual'\n[patchwork]\npeer = 'origin'\n[dual]\npublish = 'patchwork'\n").unwrap();
    ok(shim(&root, &["push", "origin"], &bin, &allowed, &lost));
    config(&root);

    commit(&root, "second", &bin, &allowed, &lost);
    // Reject Git once while Patchwork succeeds.
    let hook = bare.join("hooks/pre-receive");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    let partial = shim(&root, &["push", "origin", "main"], &bin, &allowed, &lost);
    assert!(!partial.status.success());
    let status: serde_json::Value =
        serde_json::from_slice(&ok(client(&root, &["coordination-status"])).stdout).unwrap();
    assert_eq!(status["remote"]["operation"]["patchwork"], "Succeeded");
    assert_eq!(status["remote"]["operation"]["git"], "Failed");
    assert!(!shim(&root, &["add", "file"], &bin, &allowed, &lost)
        .status
        .success());
    fs::remove_file(hook).unwrap();
    // Retry inspects both servers. Environment is needed for native SSH.
    let run_client = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_vcs-client"))
            .current_dir(&root)
            .args(args)
            .env("PRODUCT_OS_VCS_REAL_GIT", git())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env(
                "PATH",
                format!("{}:{}", bin.display(), std::env::var("PATH").unwrap()),
            )
            .env("PATCHWORK_EXCHANGE_ROOT", &allowed)
            .env("TEST_PATCHWORK", native())
            .env("TEST_LOST_ACK", &lost)
            .output()
            .unwrap()
    };
    ok(run_client(&["retry"]));
    assert_eq!(
        String::from_utf8(ok(real(&bare, &["rev-parse", "main"])).stdout)
            .unwrap()
            .trim(),
        oid(&root)
    );

    commit(&root, "third", &bin, &allowed, &lost);
    fs::write(&lost, "drop").unwrap();
    assert!(!shim(&root, &["push", "origin"], &bin, &allowed, &lost)
        .status
        .success());
    ok(run_client(&["retry"])); // The remote already accepted the lost acknowledgment.
    assert!(!lost.exists());

    ok(real(
        tmp.path(),
        &[
            "clone",
            "-q",
            bare.to_str().unwrap(),
            writer.to_str().unwrap(),
        ],
    ));
    ok(real(&writer, &["config", "user.name", "Test"]));
    ok(real(
        &writer,
        &["config", "user.email", "test@example.test"],
    ));
    bootstrap(&writer);
    config(&writer);
    peer(&writer);
    commit(&writer, "fourth", &bin, &allowed, &lost);
    commit(&writer, "fifth", &bin, &allowed, &lost);
    ok(shim(&writer, &["push", "origin"], &bin, &allowed, &lost));
    let old = oid(&root);
    ok(shim(&root, &["fetch", "origin"], &bin, &allowed, &lost));
    assert_eq!(oid(&root), old);
    // Save the native state to simulate interruption immediately after Git's
    // fast-forward, before the native projection has been published.
    let native_before = tmp.path().join("native-before");
    ok(Command::new("cp")
        .arg("-R")
        .arg(root.join(".patchwork"))
        .arg(&native_before)
        .output()
        .unwrap());
    let checkpoint_dir = root.join(".patchwork/adapters/git/checkpoints");
    fs::write(&checkpoint_dir, "simulated storage failure").unwrap();
    assert!(!shim(
        &root,
        &["pull", "--ff-only", "origin", "main"],
        &bin,
        &allowed,
        &lost,
    )
    .status
    .success());
    assert_eq!(oid(&root), old);
    fs::remove_file(checkpoint_dir).unwrap();
    ok(run_client(&["retry"]));
    assert_eq!(oid(&root), oid(&writer));
    assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "fifth");
    let checkpoints = root.join(".patchwork/adapters/git/checkpoints");
    let checkpoint = fs::read_dir(checkpoints)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(checkpoint.join("index").is_file());
    assert_eq!(
        fs::read_to_string(checkpoint.join("file-0")).unwrap(),
        "third"
    );
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(checkpoint.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["entries"][0]["path"], "file");
    let receipt_dir = root.join(".patchwork/adapters/git/remote-receipts");
    let mut receipt = fs::read_dir(receipt_dir)
        .unwrap()
        .filter_map(Result::ok)
        .find_map(|entry| {
            let value: serde_json::Value =
                serde_json::from_slice(&fs::read(entry.path()).unwrap()).unwrap();
            (value["kind"] == "Pull" && value["git_target"] == old).then_some(value)
        })
        .unwrap();
    receipt["integrating"] = true.into();
    fs::rename(root.join(".patchwork"), tmp.path().join("native-after")).unwrap();
    fs::rename(native_before, root.join(".patchwork")).unwrap();
    ok(Command::new("cp")
        .arg("-R")
        .arg(tmp.path().join("native-after/adapters/git/checkpoints"))
        .arg(root.join(".patchwork/adapters/git/checkpoints"))
        .output()
        .unwrap());
    fs::write(
        root.join(".patchwork/adapters/git/remote-operation.json"),
        serde_json::to_vec(&receipt).unwrap(),
    )
    .unwrap();
    assert!(!run_client(&["retry"]).status.success());
    let head = oid(&root);
    ok(run_client(&["retry", "--accept-head", &head]));
    assert_eq!(oid(&root), head);
    let preview: serde_json::Value =
        serde_json::from_slice(&ok(run_client(&["reconcile", "--dry-run"])).stdout).unwrap();
    assert_eq!(preview["observation"]["relation"], "synchronized");
    let git_tip = preview["observation"]["git"].as_str().unwrap();
    let patch_tip = preview["observation"]["patchwork"].as_str().unwrap();
    assert!(!run_client(&[
        "reconcile",
        "--apply",
        "--expect-git",
        &"0".repeat(git_tip.len()),
        "--expect-patchwork",
        patch_tip
    ])
    .status
    .success());
    ok(run_client(&[
        "reconcile",
        "--apply",
        "--expect-git",
        git_tip,
        "--expect-patchwork",
        patch_tip,
    ]));

    // A competing Git writer changes the destination after a partial push.
    commit(&root, "sixth", &bin, &allowed, &lost);
    let hook = bare.join("hooks/pre-receive");
    fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    fs::set_permissions(&hook, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!shim(&root, &["push", "origin"], &bin, &allowed, &lost)
        .status
        .success());
    fs::remove_file(&hook).unwrap();
    fs::write(writer.join("file"), "competing writer").unwrap();
    ok(real(&writer, &["add", "file"]));
    ok(real(&writer, &["commit", "-qm", "competing writer"]));
    ok(real(&writer, &["push", "-q", "origin", "main"]));
    assert!(!run_client(&["retry"]).status.success());
    let status: serde_json::Value =
        serde_json::from_slice(&ok(run_client(&["coordination-status"])).stdout).unwrap();
    let id = status["remote"]["operation"]["id"].as_str().unwrap();
    assert!(
        !run_client(&["reconcile", "--abandon", "--expect-operation", "wrong"])
            .status
            .success()
    );
    ok(run_client(&[
        "reconcile",
        "--abandon",
        "--expect-operation",
        id,
    ]));
    ok(shim(&root, &["fetch", "origin"], &bin, &allowed, &lost));
    let preview: serde_json::Value =
        serde_json::from_slice(&ok(run_client(&["reconcile", "--dry-run"])).stdout).unwrap();
    assert_eq!(preview["observation"]["relation"], "diverged");
    assert!(!shim(&root, &["pull", "origin"], &bin, &allowed, &lost)
        .status
        .success());
    assert!(!shim(&root, &["add", "file"], &bin, &allowed, &lost)
        .status
        .success());
    assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "sixth");
}
