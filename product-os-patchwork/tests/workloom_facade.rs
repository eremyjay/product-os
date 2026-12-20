use product_os_patchwork::workloom::{
    Cancellation, OperationError, Workloom, WorkloomOperation, WorkloomResult,
};
use std::{fs, process::Command};

#[test]
fn local_workloom_round_trip_and_tip_guard() {
    let directory = tempfile::tempdir().unwrap();
    let loom = Workloom::initialize(directory.path()).unwrap();
    let initial = loom.status().unwrap();
    assert_eq!(initial.thread, "weft");
    assert_eq!(initial.thread_revision, None);
    fs::write(directory.path().join("hello.txt"), "hello\n").unwrap();
    loom.include(&["hello.txt".into()]).unwrap();
    assert_eq!(loom.status().unwrap().pending, ["hello.txt"]);
    assert!(loom.record("wrong tip", Some("invalid")).is_err());
    let revision = loom.record("first", None).unwrap();
    let status = Workloom::open(directory.path()).unwrap().status().unwrap();
    assert_eq!(status.thread_revision.as_deref(), Some(revision.as_str()));
    assert!(status.pending.is_empty());
    assert_eq!(loom.threads().unwrap(), [("weft".into(), Some(revision))]);
    assert_eq!(loom.history(1).unwrap()[0].message, "first");
    assert!(loom.history(0).is_err());
    assert!(loom.exchange_peers().unwrap().is_empty());
}

#[test]
fn open_requires_an_exact_workloom_and_include_rejects_escape() {
    let directory = tempfile::tempdir().unwrap();
    let loom = Workloom::initialize(directory.path()).unwrap();
    let nested = directory.path().join("nested");
    fs::create_dir(&nested).unwrap();
    assert!(Workloom::open(&nested).is_err());
    assert!(loom.include(&["../outside".into()]).is_err());
    assert!(loom
        .include(&[directory.path().to_string_lossy().into_owned()])
        .is_err());
}

#[test]
fn configured_workers_are_not_dispatched_into_an_arbitrary_library_host() {
    let directory = tempfile::tempdir().unwrap();
    let loom = Workloom::initialize(directory.path()).unwrap();
    fs::write(directory.path().join("file"), "content").unwrap();
    loom.include(&["file".into()]).unwrap();
    fs::write(
        directory.path().join(".patchwork/stitch-checks/check.json"),
        "{}",
    )
    .unwrap();
    assert!(loom.record("blocked", None).is_err());
    assert_eq!(loom.status().unwrap().pending, ["file"]);
}

#[test]
fn typed_operations_report_cancellation_and_preserve_snapshots() {
    let directory = tempfile::tempdir().unwrap();
    let loom = Workloom::initialize(directory.path()).unwrap();
    fs::write(directory.path().join("file"), "content").unwrap();
    let cancelled = Cancellation::default();
    cancelled.cancel();
    assert_eq!(
        loom.perform(
            WorkloomOperation::Include {
                paths: vec!["file".into()]
            },
            &cancelled
        ),
        Err(OperationError::CancelledBeforeStart)
    );
    assert!(loom.snapshot().unwrap().pending.is_empty());
    let control = Cancellation::default();
    assert_eq!(
        loom.perform(
            WorkloomOperation::Include {
                paths: vec!["file".into()]
            },
            &control
        ),
        Ok(WorkloomResult::Included)
    );
    assert_eq!(loom.snapshot().unwrap().pending[0].path, "file");
    let revision = loom.record("first", None).unwrap();
    let snapshot = loom.snapshot().unwrap();
    assert_eq!(snapshot.revision.as_deref(), Some(revision.as_str()));
    assert_eq!(snapshot.entries[0].path, "file");
    assert!(snapshot.pending.is_empty());
    assert!(loom.recover().is_ok());
    assert!(loom.prefetch("missing", "weft").is_err());
    assert!(loom
        .publish("missing", "weft", "weft", Some(&revision))
        .is_err());
}

#[test]
fn capabilities_are_checked_on_each_operation_and_scoped_to_paths() {
    let root = tempfile::tempdir().unwrap();
    let parent = tempfile::tempdir().unwrap();
    let workloom = parent.path().join("agent");
    let cli = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_patchwork"))
            .current_dir(root.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    cli(&["init"]);
    cli(&[
        "loom",
        "create",
        "--name",
        "agent",
        "--from-thread",
        "weft",
        "--path",
        workloom.to_str().unwrap(),
    ]);
    fs::create_dir(workloom.join("src")).unwrap();
    fs::write(workloom.join("src/allowed"), "yes").unwrap();
    fs::write(workloom.join("secret"), "no").unwrap();
    let issued: serde_json::Value = serde_json::from_slice(&cli(&[
        "capability",
        "issue",
        "--workloom",
        "agent",
        "--actor-id",
        "agent-42",
        "--role",
        "contributor",
        "--path",
        "src",
        "--json",
    ]))
    .unwrap();
    let token = issued["token"].as_str().unwrap();
    let grant = issued["grant_id"].as_str().unwrap();
    assert!(Workloom::open(&workloom).is_err());
    assert!(Workloom::open_with_capability(&workloom, "invalid").is_err());
    let loom = Workloom::open_with_capability(&workloom, token).unwrap();
    assert_eq!(loom.status().unwrap().unrecorded, ["src/allowed"]);
    assert!(loom.include(&["secret".into()]).is_err());
    loom.include(&["src/allowed".into()]).unwrap();
    loom.record("scoped", None).unwrap();
    assert!(loom.history(1).is_err());
    cli(&["capability", "revoke", grant]);
    assert!(loom.status().is_err());
    assert!(loom.include(&["src/allowed".into()]).is_err());
}

#[cfg(unix)]
#[test]
fn named_peer_exchange_worker() {
    let Some(source) = std::env::var_os("PATCHWORK_FACADE_TEST_SOURCE") else {
        return;
    };
    let loom = Workloom::open(source).unwrap();
    let tip = loom.status().unwrap().thread_revision.unwrap();
    let published = loom.publish("origin", "weft", "weft", Some(&tip)).unwrap();
    assert_eq!(published.tip.as_deref(), Some(tip.as_str()));
    let fetched = loom.prefetch("origin", "weft").unwrap();
    assert_eq!(fetched.tip.as_deref(), Some(tip.as_str()));
}

#[cfg(unix)]
#[test]
fn named_peer_exchange_round_trip() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let source = root.path().join("source");
    let remote = root.path().join("remote");
    let bin = root.path().join("bin");
    for path in [&source, &remote, &bin] {
        fs::create_dir(path).unwrap();
    }
    let loom = Workloom::initialize(&source).unwrap();
    Workloom::initialize(&remote).unwrap();
    fs::write(source.join("file"), "hello").unwrap();
    loom.include(&["file".into()]).unwrap();
    loom.record("first", None).unwrap();
    let binary = env!("CARGO_BIN_EXE_patchwork");
    let added = Command::new(binary)
        .current_dir(&source)
        .args([
            "thread",
            "exchange",
            "peer",
            "add",
            "origin",
            "--to",
            "test-endpoint",
            "--repository",
            "remote",
        ])
        .output()
        .unwrap();
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let ssh = bin.join("ssh");
    fs::write(
        &ssh,
        format!("#!/bin/sh\nexec '{binary}' thread exchange serve\n"),
    )
    .unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).unwrap();
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap();
    let result = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "named_peer_exchange_worker", "--nocapture"])
        .env("PATH", path)
        .env("PATCHWORK_EXCHANGE_ROOT", root.path())
        .env("PATCHWORK_FACADE_TEST_SOURCE", &source)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(
        !stdout.contains("Published '") && !stdout.contains("Prefetched "),
        "{stdout}"
    );
}
