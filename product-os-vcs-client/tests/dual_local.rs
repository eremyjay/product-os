use product_os_patchwork::{git_coordination, workloom::Workloom};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn real(root: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap()
}

fn ok(output: Output) -> Output {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn setup(root: &Path) {
    ok(real(root, &["init", "-q", "-b", "main"]));
    ok(real(root, &["config", "user.name", "Test User"]));
    ok(real(root, &["config", "user.email", "test@example.test"]));
}

fn client(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_vcs-client"))
        .current_dir(root)
        .args(args)
        .env("PRODUCT_OS_VCS_REAL_GIT", real_git())
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap()
}

fn real_git() -> std::path::PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|p| p.join("git"))
        .find(|p| p.is_file())
        .unwrap()
        .canonicalize()
        .unwrap()
}

fn shim(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_git"))
        .current_dir(root)
        .args(args)
        .env("PRODUCT_OS_VCS_MODE", "dual")
        .env("PRODUCT_OS_VCS_REAL_GIT", real_git())
        .env(
            "PRODUCT_OS_VCS_CONFIG",
            root.parent().unwrap().join("user-config.toml"),
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap()
}

fn bootstrap(root: &Path) {
    let preview = ok(client(root, &["bootstrap"]));
    let value: serde_json::Value = serde_json::from_slice(&preview.stdout).unwrap();
    let id = value["preview"]["source_state_id"].as_str().unwrap();
    ok(client(root, &["bootstrap", "--apply", "--expect", id]));
}

#[test]
fn bootstrap_preserves_git_and_projects_index_and_actual_commits() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("user-config.toml"), "schema_version = 1\n").unwrap();
    let root = temp.path().join("repo");
    fs::create_dir(&root).unwrap();
    setup(&root);
    fs::write(root.join("file"), "first\n").unwrap();
    ok(real(&root, &["add", "file"]));
    ok(real(&root, &["commit", "-qm", "first"]));
    let old = ok(real(&root, &["rev-parse", "HEAD"])).stdout;
    fs::write(root.join("file"), "staged\n").unwrap();
    ok(real(&root, &["add", "file"]));
    fs::write(root.join("file"), "working\n").unwrap();
    let index = ok(real(&root, &["ls-files", "--stage", "-z"])).stdout;
    bootstrap(&root);
    assert_eq!(ok(real(&root, &["rev-parse", "HEAD"])).stdout, old);
    assert_eq!(
        ok(real(&root, &["ls-files", "--stage", "-z"])).stdout,
        index
    );
    assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "working\n");
    assert!(ok(real(&root, &["check-ignore", ".patchwork/format.json"]))
        .status
        .success());
    let loom = Workloom::open(&root).unwrap();
    assert_eq!(loom.status().unwrap().pending, vec!["file"]);
    ok(shim(&root, &["commit", "-m", "second"]));
    assert_eq!(ok(real(&root, &["show", "HEAD:file"])).stdout, b"staged\n");
    assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "working\n");
    assert_eq!(loom.status().unwrap().modified, vec!["file"]);
    fs::write(root.join("file"), "staged\n").unwrap();
    assert!(loom.status().unwrap().modified.is_empty());
    let state = git_coordination::coordination_status(&root).unwrap();
    let head = String::from_utf8(ok(real(&root, &["rev-parse", "HEAD"])).stdout).unwrap();
    assert_eq!(state.git_head.as_deref(), Some(head.trim()));
    assert_eq!(state.mappings.get(head.trim()), state.native_tip.as_ref());
    let retained = root.join(".patchwork/adapters/git/compatibility.git");
    assert!(Command::new("git")
        .arg("--git-dir")
        .arg(retained)
        .args(["cat-file", "-e", head.trim()])
        .status()
        .unwrap()
        .success());
}

#[test]
fn stage_projects_deletion_and_rejects_external_drift() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("user-config.toml"), "schema_version = 1\n").unwrap();
    let root = temp.path().join("repo");
    fs::create_dir(&root).unwrap();
    setup(&root);
    fs::write(root.join("file"), "first\n").unwrap();
    ok(real(&root, &["add", "file"]));
    ok(real(&root, &["commit", "-qm", "first"]));
    bootstrap(&root);
    fs::remove_file(root.join("file")).unwrap();
    ok(shim(&root, &["add", "-A"]));
    assert_eq!(
        Workloom::open(&root).unwrap().status().unwrap().pending,
        vec!["file"]
    );
    ok(shim(&root, &["commit", "-m", "delete"]));
    assert!(Workloom::open(&root)
        .unwrap()
        .status()
        .unwrap()
        .pending
        .is_empty());
    fs::write(root.join("external"), "external\n").unwrap();
    ok(real(&root, &["add", "external"]));
    assert!(!shim(&root, &["commit", "-m", "blocked"]).status.success());
    ok(client(&root, &["sync"]));
    ok(shim(&root, &["commit", "-m", "external"]));
}

#[test]
fn unstaging_projects_the_index_without_touching_working_files() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("user-config.toml"), "schema_version = 1\n").unwrap();
    let root = temp.path().join("repo");
    fs::create_dir(&root).unwrap();
    setup(&root);
    fs::write(root.join("file"), "first\n").unwrap();
    ok(real(&root, &["add", "file"]));
    ok(real(&root, &["commit", "-qm", "first"]));
    bootstrap(&root);
    fs::write(root.join("file"), "second\n").unwrap();
    ok(shim(&root, &["add", "file"]));
    ok(shim(&root, &["restore", "--staged", "--", "file"]));
    let loom = Workloom::open(&root).unwrap();
    assert!(loom.status().unwrap().pending.is_empty());
    assert_eq!(loom.status().unwrap().modified, vec!["file"]);
    ok(shim(&root, &["add", "file"]));
    ok(shim(&root, &["reset", "HEAD", "--", "file"]));
    assert!(loom.status().unwrap().pending.is_empty());
    assert_eq!(fs::read_to_string(root.join("file")).unwrap(), "second\n");
}

#[test]
fn bootstrap_empty_repository_and_reject_unsupported_operations() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("user-config.toml"), "schema_version = 1\n").unwrap();
    let root = temp.path().join("repo");
    fs::create_dir(&root).unwrap();
    setup(&root);
    bootstrap(&root);
    fs::write(root.join("file"), "hello\n").unwrap();
    ok(shim(&root, &["add", "."]));
    ok(shim(&root, &["commit", "-m", "initial"]));
    assert!(!shim(&root, &["reset", "--hard"]).status.success());
    assert!(!shim(&root, &["commit", "--amend", "-m", "bad"])
        .status
        .success());
    assert!(
        !client(&root, &["bootstrap", "--apply", "--expect", "invalid"])
            .status
            .success()
    );
}

#[test]
fn interrupted_commit_requires_explicit_head_and_never_replays_git() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("user-config.toml"), "schema_version = 1\n").unwrap();
    let root = temp.path().join("repo");
    fs::create_dir(&root).unwrap();
    setup(&root);
    fs::write(root.join("file"), "first\n").unwrap();
    ok(real(&root, &["add", "file"]));
    ok(real(&root, &["commit", "-qm", "first"]));
    bootstrap(&root);
    fs::write(root.join("file"), "second\n").unwrap();
    ok(shim(&root, &["add", "file"]));
    let state = git_coordination::coordination_status(&root).unwrap();
    let journal = root.join(".patchwork/adapters/git/client-operation.json");
    fs::write(&journal, serde_json::to_vec(&serde_json::json!({
        "version": 1, "id": "test", "kind": "Commit", "branch": state.git_branch,
        "previous_head": state.git_head, "finished": false, "observed_head": null, "exit_code": null
    })).unwrap()).unwrap();
    assert!(!client(&root, &["recover"]).status.success());
    assert!(journal.exists());
    ok(real(&root, &["commit", "-qm", "second"]));
    let head = String::from_utf8(ok(real(&root, &["rev-parse", "HEAD"])).stdout).unwrap();
    assert!(!client(&root, &["recover"]).status.success());
    assert!(journal.exists());
    ok(client(&root, &["recover", "--accept-head", head.trim()]));
    assert!(!journal.exists());
    assert_eq!(
        ok(real(&root, &["rev-list", "--count", "HEAD"])).stdout,
        b"2\n"
    );
    assert_eq!(
        git_coordination::coordination_status(&root)
            .unwrap()
            .git_head
            .as_deref(),
        Some(head.trim())
    );
}

#[cfg(unix)]
#[test]
fn commit_hook_changes_are_projected_and_nested_git_does_not_deadlock() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("user-config.toml"), "schema_version = 1\n").unwrap();
    let root = temp.path().join("repo");
    fs::create_dir(&root).unwrap();
    setup(&root);
    fs::write(root.join("file"), "first\n").unwrap();
    ok(real(&root, &["add", "file"]));
    ok(real(&root, &["commit", "-qm", "first"]));
    bootstrap(&root);
    fs::write(root.join("file"), "second\n").unwrap();
    ok(shim(&root, &["add", "file"]));
    let hook = root.join(".git/hooks/pre-commit");
    fs::write(
        &hook,
        "#!/bin/sh\nprintf 'from hook\\n' > hook-file\ngit add hook-file\n",
    )
    .unwrap();
    fs::set_permissions(hook, fs::Permissions::from_mode(0o755)).unwrap();
    let shim_dir = Path::new(env!("CARGO_BIN_EXE_git")).parent().unwrap();
    let mut path = vec![shim_dir.to_path_buf()];
    path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    let output = Command::new(env!("CARGO_BIN_EXE_git"))
        .current_dir(&root)
        .args(["commit", "-m", "hooked"])
        .env("PATH", std::env::join_paths(path).unwrap())
        .env("PRODUCT_OS_VCS_MODE", "dual")
        .env("PRODUCT_OS_VCS_REAL_GIT", real_git())
        .env(
            "PRODUCT_OS_VCS_CONFIG",
            temp.path().join("user-config.toml"),
        )
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    ok(output);
    assert_eq!(
        ok(real(&root, &["show", "HEAD:hook-file"])).stdout,
        b"from hook\n"
    );
    fs::write(root.join("hook-file"), "changed\n").unwrap();
    assert_eq!(
        Workloom::open(&root).unwrap().status().unwrap().modified,
        vec!["hook-file"]
    );
}

#[cfg(unix)]
#[test]
fn partial_staging_modes_and_symlinks_use_the_git_index() {
    use std::{
        io::Write,
        os::unix::fs::{symlink, PermissionsExt},
        process::Stdio,
    };
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("user-config.toml"), "schema_version = 1\n").unwrap();
    let root = temp.path().join("repo");
    fs::create_dir(&root).unwrap();
    setup(&root);
    let original = (1..=40).map(|n| format!("line {n}\n")).collect::<String>();
    fs::write(root.join("file"), &original).unwrap();
    ok(real(&root, &["add", "file"]));
    ok(real(&root, &["commit", "-qm", "first"]));
    bootstrap(&root);
    let edited = original
        .replace("line 2\n", "first edit\n")
        .replace("line 39\n", "last edit\n");
    fs::write(root.join("file"), edited).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_git"))
        .current_dir(&root)
        .args(["add", "-p", "file"])
        .env("PRODUCT_OS_VCS_MODE", "dual")
        .env("PRODUCT_OS_VCS_REAL_GIT", real_git())
        .env(
            "PRODUCT_OS_VCS_CONFIG",
            temp.path().join("user-config.toml"),
        )
        .env("GIT_PAGER", "cat")
        .env("TERM", "dumb")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"y\nn\n").unwrap();
    ok(child.wait_with_output().unwrap());
    let staged = ok(real(&root, &["show", ":file"])).stdout;
    assert!(String::from_utf8_lossy(&staged).contains("first edit"));
    assert!(!String::from_utf8_lossy(&staged).contains("last edit"));
    fs::write(root.join("script"), "#!/bin/sh\n").unwrap();
    fs::set_permissions(root.join("script"), fs::Permissions::from_mode(0o755)).unwrap();
    symlink("file", root.join("link")).unwrap();
    ok(shim(&root, &["add", "script", "link"]));
    ok(shim(&root, &["commit", "-m", "partial"]));
    assert_eq!(ok(real(&root, &["show", "HEAD:file"])).stdout, staged);
    let loom = Workloom::open(&root).unwrap();
    let snapshot = loom.snapshot().unwrap();
    assert!(snapshot
        .entries
        .iter()
        .any(|e| e.path == "script" && e.executable));
    assert!(snapshot
        .entries
        .iter()
        .any(|e| e.path == "link" && e.kind == "symlink"));
    assert_eq!(loom.status().unwrap().modified, vec!["file"]);
    fs::write(root.join("file"), staged).unwrap();
    assert!(loom.status().unwrap().modified.is_empty());
}

#[test]
fn bootstrap_preserves_branches_annotated_tags_and_merge_ancestry() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("user-config.toml"), "schema_version = 1\n").unwrap();
    let root = temp.path().join("repo");
    fs::create_dir(&root).unwrap();
    setup(&root);
    fs::write(root.join("base"), "base\n").unwrap();
    ok(real(&root, &["add", "."]));
    ok(real(&root, &["commit", "-qm", "base"]));
    ok(real(&root, &["switch", "-qc", "feature"]));
    fs::write(root.join("feature"), "feature\n").unwrap();
    ok(real(&root, &["add", "."]));
    ok(real(&root, &["commit", "-qm", "feature"]));
    ok(real(&root, &["tag", "-a", "v1", "-m", "annotated"]));
    let tag = String::from_utf8(ok(real(&root, &["rev-parse", "v1"])).stdout).unwrap();
    ok(real(&root, &["switch", "-q", "main"]));
    fs::write(root.join("main"), "main\n").unwrap();
    ok(real(&root, &["add", "."]));
    ok(real(&root, &["commit", "-qm", "main"]));
    ok(real(
        &root,
        &["merge", "--no-ff", "-qm", "merge", "feature"],
    ));
    bootstrap(&root);
    let loom = Workloom::open(&root).unwrap();
    assert!(loom.threads().unwrap().len() >= 2);
    assert_eq!(loom.history(1).unwrap()[0].parents.len(), 2);
    let retained = root.join(".patchwork/adapters/git/compatibility.git");
    assert!(Command::new("git")
        .arg("--git-dir")
        .arg(retained)
        .args(["cat-file", "-t", tag.trim()])
        .output()
        .is_ok_and(|out| out.stdout == b"tag\n"));
}

#[test]
fn concurrent_staging_is_serialized() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("user-config.toml"), "schema_version = 1\n").unwrap();
    let root = temp.path().join("repo");
    fs::create_dir(&root).unwrap();
    setup(&root);
    bootstrap(&root);
    fs::write(root.join("a"), "a\n").unwrap();
    fs::write(root.join("b"), "b\n").unwrap();
    let threads: Vec<_> = ["a", "b"]
        .into_iter()
        .map(|path| {
            let root = root.clone();
            std::thread::spawn(move || ok(shim(&root, &["add", path])))
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(
        Workloom::open(&root).unwrap().status().unwrap().pending,
        vec!["a", "b"]
    );
}

#[test]
fn dual_init_and_local_clone_publish_new_destinations() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("user-config.toml"), "schema_version = 1\n").unwrap();
    let create = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_git"))
            .current_dir(root)
            .args(args)
            .env("PRODUCT_OS_VCS_MODE", "dual")
            .env("PRODUCT_OS_VCS_REAL_GIT", real_git())
            .env("PRODUCT_OS_VCS_CONFIG", root.join("user-config.toml"))
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .unwrap()
    };
    ok(create(&["init", "-q", "source"]));
    let source = root.join("source");
    ok(real(&source, &["config", "user.name", "Test User"]));
    ok(real(
        &source,
        &["config", "user.email", "test@example.test"],
    ));
    fs::write(source.join("file"), "hello\n").unwrap();
    ok(shim(&source, &["add", "file"]));
    ok(shim(&source, &["commit", "-m", "initial"]));
    ok(create(&["clone", "-q", "source", "copy"]));
    let copy = root.join("copy");
    assert_eq!(fs::read_to_string(copy.join("file")).unwrap(), "hello\n");
    assert!(git_coordination::validate_coordination(&copy, &real_git()).is_ok());
    assert!(!create(&["init", "copy"]).status.success());
    assert_eq!(fs::read_to_string(copy.join("file")).unwrap(), "hello\n");
    assert!(!fs::read_dir(root).unwrap().any(|e| e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".product-os-vcs-create-")));
}

#[test]
fn failed_native_projection_recovers_without_a_second_git_commit() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("user-config.toml"), "schema_version = 1\n").unwrap();
    let root = temp.path().join("repo");
    fs::create_dir(&root).unwrap();
    setup(&root);
    fs::write(root.join("file"), "first\n").unwrap();
    ok(real(&root, &["add", "file"]));
    ok(real(&root, &["commit", "-qm", "first"]));
    bootstrap(&root);
    fs::write(root.join("file"), "second\n").unwrap();
    ok(shim(&root, &["add", "file"]));
    let failed = Command::new(env!("CARGO_BIN_EXE_git"))
        .current_dir(&root)
        .args(["commit", "-m", "second"])
        .env("PRODUCT_OS_VCS_MODE", "dual")
        .env("PRODUCT_OS_VCS_REAL_GIT", real_git())
        .env(
            "PRODUCT_OS_VCS_CONFIG",
            temp.path().join("user-config.toml"),
        )
        .env("PATCHWORK_IO_FAIL_AT", "record-seam-write")
        .env("PATCHWORK_IO_FAIL_KIND", "storage-full")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .output()
        .unwrap();
    assert!(!failed.status.success());
    let head = ok(real(&root, &["rev-parse", "HEAD"])).stdout;
    assert!(root
        .join(".patchwork/adapters/git/client-operation.json")
        .is_file());
    ok(client(&root, &["recover"]));
    assert_eq!(ok(real(&root, &["rev-parse", "HEAD"])).stdout, head);
    assert_eq!(
        ok(real(&root, &["rev-list", "--count", "HEAD"])).stdout,
        b"2\n"
    );
    assert!(!root
        .join(".patchwork/adapters/git/client-operation.json")
        .exists());
    assert!(git_coordination::validate_coordination(&root, &real_git()).is_ok());
}

#[test]
fn linked_worktree_bootstrap_keeps_its_git_index_and_files() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("user-config.toml"), "schema_version = 1\n").unwrap();
    let main = temp.path().join("main");
    fs::create_dir(&main).unwrap();
    setup(&main);
    fs::write(main.join("file"), "first\n").unwrap();
    ok(real(&main, &["add", "file"]));
    ok(real(&main, &["commit", "-qm", "first"]));
    let linked = temp.path().join("linked");
    ok(real(
        &main,
        &[
            "worktree",
            "add",
            "-qb",
            "feature",
            linked.to_str().unwrap(),
        ],
    ));
    let index = ok(real(&linked, &["ls-files", "--stage", "-z"])).stdout;
    bootstrap(&linked);
    assert_eq!(
        ok(real(&linked, &["ls-files", "--stage", "-z"])).stdout,
        index
    );
    fs::write(linked.join("file"), "second\n").unwrap();
    ok(shim(&linked, &["add", "file"]));
    ok(shim(&linked, &["commit", "-m", "second"]));
    assert_eq!(fs::read_to_string(main.join("file")).unwrap(), "first\n");
    assert!(git_coordination::validate_coordination(&linked, &real_git()).is_ok());
}

#[test]
fn unsupported_index_and_replacement_refs_are_rejected_before_writes() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("user-config.toml"), "schema_version = 1\n").unwrap();
    let root = temp.path().join("repo");
    fs::create_dir(&root).unwrap();
    setup(&root);
    fs::write(root.join("file"), "first\n").unwrap();
    ok(real(&root, &["add", "-N", "file"]));
    assert!(!client(&root, &["bootstrap"]).status.success());
    assert!(!root.join(".patchwork").exists());
    ok(real(&root, &["add", "file"]));
    ok(real(&root, &["commit", "-qm", "first"]));
    bootstrap(&root);
    let head = String::from_utf8(ok(real(&root, &["rev-parse", "HEAD"])).stdout).unwrap();
    let index = ok(real(&root, &["ls-files", "--stage", "-z"])).stdout;
    ok(real(
        &root,
        &[
            "update-ref",
            &format!("refs/replace/{}", head.trim()),
            head.trim(),
        ],
    ));
    fs::write(root.join("file"), "second\n").unwrap();
    assert!(!shim(&root, &["add", "file"]).status.success());
    assert_eq!(
        ok(real(&root, &["ls-files", "--stage", "-z"])).stdout,
        index
    );
    assert!(!root
        .join(".patchwork/adapters/git/client-operation.json")
        .exists());
}

#[test]
fn sha256_git_object_ids_are_retained_when_supported() {
    let temp = tempfile::tempdir().unwrap();
    fs::write(temp.path().join("user-config.toml"), "schema_version = 1\n").unwrap();
    let root = temp.path().join("repo");
    fs::create_dir(&root).unwrap();
    if !real(
        &root,
        &["init", "-q", "-b", "main", "--object-format=sha256"],
    )
    .status
    .success()
    {
        return;
    }
    ok(real(&root, &["config", "user.name", "Test User"]));
    ok(real(&root, &["config", "user.email", "test@example.test"]));
    fs::write(root.join("file"), "first\n").unwrap();
    ok(real(&root, &["add", "file"]));
    ok(real(&root, &["commit", "-qm", "first"]));
    bootstrap(&root);
    fs::write(root.join("file"), "second\n").unwrap();
    ok(shim(&root, &["add", "file"]));
    ok(shim(&root, &["commit", "-m", "second"]));
    let state = git_coordination::coordination_status(&root).unwrap();
    assert_eq!(state.git_head.as_ref().unwrap().len(), 64);
    assert!(state
        .mappings
        .contains_key(state.git_head.as_ref().unwrap()));
}
