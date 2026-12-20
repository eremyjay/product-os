use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn invoke(directory: &Path, args: &[String], crash_at: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_patchwork"));
    command.current_dir(directory).args(args);
    if let Some(point) = crash_at {
        command.env("PATCHWORK_CRASH_AT", point);
    }
    command.output().unwrap()
}

fn run(directory: &Path, args: &[&str]) -> Output {
    invoke(
        directory,
        &args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>(),
        None,
    )
}

fn succeed(output: Output) -> Output {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

fn json(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).unwrap()
}

fn assert_tree_excludes(directory: &Path, forbidden: &str) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            assert_tree_excludes(&path, forbidden);
        } else {
            let bytes = fs::read(&path).unwrap();
            assert!(
                !String::from_utf8_lossy(&bytes).contains(forbidden),
                "unexpected private text in {}",
                path.display()
            );
        }
    }
}

fn record_handoff(root: &Path) -> (String, String) {
    succeed(run(root, &["init"]));
    fs::write(root.join("baseline.txt"), "coordination base\n").unwrap();
    succeed(run(root, &["include", "baseline.txt"]));
    succeed(run(root, &["record", "-m", "coordination baseline"]));
    let threads = json(&succeed(run(root, &["thread", "list", "--json"])));
    let baseline_revision = threads["threads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|thread| thread["name"] == "weft")
        .unwrap()["revision"]
        .as_str()
        .unwrap()
        .to_owned();

    let started = succeed(run(
        root,
        &[
            "loom",
            "coordination",
            "session",
            "start",
            "--task-id",
            "task-42",
            "--actor-id",
            "agent-a",
            "--kind",
            "agent",
            "--thread",
            "weft",
            "--conversation-provider",
            "codex",
            "--conversation-thread",
            "private-conversation-42",
            "--json",
        ],
    ));
    let session_id = json(&started)["session"]["id"].as_str().unwrap().to_owned();

    let fixtures = root.parent().unwrap();
    let local_event = fixtures.join("local-event.json");
    fs::write(
        &local_event,
        r#"{"kind":"checkpoint","summary":"LOCAL SECRET","visibility":"local"}"#,
    )
    .unwrap();
    let args = vec![
        "loom".into(),
        "coordination".into(),
        "event".into(),
        "append".into(),
        session_id.clone(),
        "--from-json".into(),
        local_event.to_string_lossy().into_owned(),
        "--actor-id".into(),
        "agent-a".into(),
    ];
    succeed(invoke(root, &args, None));

    let public_event = fixtures.join("public-event.json");
    fs::write(
        &public_event,
        r#"{"kind":"checkpoint","summary":"portable checkpoint","paths":["src/lib.rs"],"visibility":"exportable"}"#,
    )
    .unwrap();
    let args = vec![
        "loom".into(),
        "coordination".into(),
        "event".into(),
        "append".into(),
        session_id.clone(),
        "--from-json".into(),
        public_event.to_string_lossy().into_owned(),
        "--actor-id".into(),
        "agent-a".into(),
    ];
    succeed(invoke(root, &args, None));

    let handoff = fixtures.join("handoff.json");
    let handoff_body = serde_json::json!({
        "goal":"finish the coordination change",
        "completed":["stored a portable checkpoint"],
        "decisions":["keep the provider thread private"],
        "open_items":["verify the receiver"],
        "blockers":[],
        "validation":["release tests pending"],
        "risks":[],
        "next_actions":["inspect imported context"],
        "evidence_ids":[baseline_revision],
        "visibility":"exportable"
    });
    fs::write(&handoff, serde_json::to_vec(&handoff_body).unwrap()).unwrap();
    let args = vec![
        "loom".into(),
        "coordination".into(),
        "handoff".into(),
        "set".into(),
        session_id.clone(),
        "--from-json".into(),
        handoff.to_string_lossy().into_owned(),
        "--actor-id".into(),
        "agent-a".into(),
        "--json".into(),
    ];
    succeed(invoke(root, &args, None));

    let args = vec![
        "loom".into(),
        "coordination".into(),
        "session".into(),
        "resume".into(),
        session_id.clone(),
        "--actor-id".into(),
        "human-b".into(),
        "--kind".into(),
        "human".into(),
        "--json".into(),
    ];
    let resumed = succeed(invoke(root, &args, None));
    let resumed_value = json(&resumed);
    assert_eq!(resumed_value["session"]["parent_session_id"], session_id);
    assert_eq!(resumed_value["session"]["actor_id"], "human-b");
    (session_id, baseline_revision)
}

#[test]
fn bundle_round_trip_exports_only_selected_thread_handoff_context() {
    let parent = tempdir().unwrap();
    let root = parent.path().join("source");
    fs::create_dir_all(&root).unwrap();
    let (session_id, baseline_revision) = record_handoff(&root);

    let local_context = succeed(run(
        &root,
        &[
            "loom",
            "coordination",
            "context",
            "--task-id",
            "task-42",
            "--thread",
            "weft",
            "--json",
        ],
    ));
    let local_context = json(&local_context);
    assert!(local_context["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|session| {
            session["id"] == session_id
                && session["status"] == "handed_off"
                && session["stale"] == false
                && session["latest_handoff"]["thread_tip"] == baseline_revision
                && session["latest_handoff"]["body"]["goal"] == "finish the coordination change"
        }));
    assert!(local_context["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|session| {
            session["actor_id"] == "human-b" && session["parent_session_id"] == session_id
        }));

    let lean_bundle = parent.path().join("lean-bundle");
    let lean = succeed(run(
        &root,
        &[
            "swatch",
            "bundle",
            "create",
            lean_bundle.to_str().unwrap(),
            "--json",
        ],
    ));
    let lean = json(&lean);
    assert_eq!(lean["loom_coordination_included"], false);
    assert_eq!(lean["loom_coordination_records"], 0);
    assert!(lean["loom_coordination_omitted_records"].as_u64().unwrap() > 0);

    let bundle = parent.path().join("handoff-bundle");
    let created = succeed(run(
        &root,
        &[
            "swatch",
            "bundle",
            "create",
            bundle.to_str().unwrap(),
            "--include-loom-coordination",
            "--thread",
            "weft",
            "--json",
        ],
    ));
    assert!(
        json(&created)["loom_coordination_records"]
            .as_u64()
            .unwrap()
            > 0
    );
    succeed(run(
        &root,
        &[
            "swatch",
            "bundle",
            "verify",
            bundle.to_str().unwrap(),
            "--json",
        ],
    ));
    let manifest = fs::read_to_string(bundle.join("patchwork-swatch-bundle.json")).unwrap();
    assert!(manifest.contains("finish the coordination change"));
    assert!(manifest.contains("portable checkpoint"));
    assert!(!manifest.contains("private-conversation-42"));
    assert!(!manifest.contains("LOCAL SECRET"));
    assert_tree_excludes(&bundle, "private-conversation-42");
    assert_tree_excludes(&bundle, "LOCAL SECRET");

    let restored = parent.path().join("restored");
    let restored_result = succeed(run(
        parent.path(),
        &[
            "swatch",
            "bundle",
            "restore",
            bundle.to_str().unwrap(),
            "--to",
            restored.to_str().unwrap(),
            "--json",
        ],
    ));
    let restored_root =
        Path::new(json(&restored_result)["repository"].as_str().unwrap()).to_path_buf();
    let context = succeed(run(
        &restored_root,
        &[
            "loom",
            "coordination",
            "context",
            "--task-id",
            "task-42",
            "--thread",
            "weft",
            "--json",
        ],
    ));
    let context = json(&context);
    assert!(context["imported_handoffs"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| {
            item["record"]["body"]["body"]["goal"] == "finish the coordination change"
                && item["record"]["body"]["body"]["evidence_ids"][0] == baseline_revision
        }));
    assert!(context["imported_sessions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| {
            item["record"]["source_session_id"] == session_id && item["provenance"] == "unverified"
        }));
}

#[test]
fn exchange_import_round_trip_and_same_tip_retry_are_idempotent() {
    let parent = tempdir().unwrap();
    let source = parent.path().join("source");
    fs::create_dir_all(&source).unwrap();
    let (_, baseline_revision) = record_handoff(&source);

    let package = parent.path().join("exchange");
    let prepared = succeed(run(
        &source,
        &[
            "thread",
            "exchange",
            "prepare",
            "weft",
            "--to",
            package.to_str().unwrap(),
            "--include-loom-coordination",
            "--json",
        ],
    ));
    assert!(json(&prepared)["coordination_records"].as_u64().unwrap() > 0);
    let manifest: Value =
        serde_json::from_slice(&fs::read(package.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["protocol_version"], 4);
    assert_tree_excludes(&package, "private-conversation-42");
    assert_tree_excludes(&package, "LOCAL SECRET");

    let receiver = parent.path().join("receiver");
    fs::create_dir_all(&receiver).unwrap();
    succeed(run(&receiver, &["init"]));
    let args = vec![
        "thread".into(),
        "exchange".into(),
        "receive".into(),
        package.to_string_lossy().into_owned(),
        "--as".into(),
        "weft".into(),
        "--expect-current-revision".into(),
        "empty".into(),
        "--json".into(),
    ];
    let received = succeed(invoke(&receiver, &args, None));
    assert_eq!(json(&received)["received"], true);
    succeed(run(&receiver, &["verify"]));
    let context = succeed(run(
        &receiver,
        &[
            "loom",
            "coordination",
            "context",
            "--task-id",
            "task-42",
            "--thread",
            "weft",
            "--json",
        ],
    ));
    let context = json(&context);
    assert!(
        context["imported_handoffs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| {
                item["record"]["body"]["body"]["goal"] == "finish the coordination change"
                    && item["record"]["body"]["body"]["evidence_ids"][0] == baseline_revision
            }),
        "received context did not contain the handoff: {context:#}"
    );

    let repeated = succeed(run(
        &receiver,
        &[
            "thread",
            "exchange",
            "receive",
            package.to_str().unwrap(),
            "--as",
            "weft",
            "--json",
        ],
    ));
    assert_eq!(json(&repeated)["no_op"], true);
    let context = succeed(run(
        &receiver,
        &[
            "loom",
            "coordination",
            "context",
            "--task-id",
            "task-42",
            "--thread",
            "weft",
            "--json",
        ],
    ));
    assert_eq!(
        json(&context)["imported_handoffs"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
