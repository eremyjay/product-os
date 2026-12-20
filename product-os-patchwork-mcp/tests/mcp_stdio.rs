use serde_json::{json, Value};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, Command},
    time::timeout,
};

async fn send(input: &mut ChildStdin, message: Value) {
    let mut line = serde_json::to_vec(&message).unwrap();
    line.push(b'\n');
    input.write_all(&line).await.unwrap();
    input.flush().await.unwrap();
}

async fn response(output: &mut BufReader<tokio::process::ChildStdout>, id: u64) -> Value {
    timeout(Duration::from_secs(30), async {
        loop {
            let mut line = String::new();
            assert_ne!(output.read_line(&mut line).await.unwrap(), 0, "MCP closed");
            let message: Value = serde_json::from_str(&line).unwrap();
            if message["id"] == id {
                assert!(message.get("error").is_none(), "{message}");
                return message["result"].clone();
            }
        }
    })
    .await
    .expect("MCP response timed out")
}

#[tokio::test]
async fn bundled_mcp_serves_workloom_status() {
    let workloom = tempfile::tempdir().unwrap();
    product_os_patchwork::workloom::Workloom::initialize(workloom.path()).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_patchwork-mcp"))
        .arg("--workloom")
        .arg(workloom.path())
        .arg("--patchwork-bin")
        .arg(env!("CARGO_BIN_EXE_patchwork-mcp"))
        .env_remove("PATCHWORK_WORKING_DIRECTORY")
        .env_remove("PATCHWORK_BIN")
        .env_remove("PATCHWORK_CAPABILITY_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    send(
        &mut input,
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "initialize",
            "params": {"protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "patchwork-test", "version": "1"}}
        }),
    )
    .await;
    let initialized = response(&mut output, 1).await;
    assert!(initialized["capabilities"]["tools"].is_object());
    send(
        &mut input,
        json!({
            "jsonrpc": "2.0", "method": "notifications/initialized", "params": {}
        }),
    )
    .await;
    send(
        &mut input,
        json!({
            "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}
        }),
    )
    .await;
    let tools = response(&mut output, 2).await;
    assert!(tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tool| tool["name"] == "patchwork.status"));
    send(
        &mut input,
        json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {"name": "patchwork.status", "arguments": {}}
        }),
    )
    .await;
    let status = response(&mut output, 3).await;
    assert_eq!(status["structuredContent"]["ok"], true, "{status}");
    assert_eq!(status["structuredContent"]["data"]["schema_version"], 1);
    std::fs::write(workloom.path().join("hello.txt"), "hello\n").unwrap();
    send(
        &mut input,
        json!({
            "jsonrpc": "2.0", "id": 4, "method": "tools/call",
            "params": {"name": "patchwork.include", "arguments": {"paths": ["hello.txt"]}}
        }),
    )
    .await;
    let included = response(&mut output, 4).await;
    assert_eq!(included["structuredContent"]["ok"], true, "{included}");
    send(
        &mut input,
        json!({
            "jsonrpc": "2.0", "id": 5, "method": "tools/call",
            "params": {"name": "patchwork.record", "arguments": {
                "message": "initial revision", "expected_thread_tip": "empty"
            }}
        }),
    )
    .await;
    let recorded = response(&mut output, 5).await;
    assert_eq!(recorded["structuredContent"]["ok"], true, "{recorded}");
    drop(input);
    timeout(Duration::from_secs(10), child.wait())
        .await
        .unwrap()
        .unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn coordinated_tools_are_scoped_and_replay_safe() {
    use std::path::Path;
    use std::process::Command as SyncCommand;

    fn git(root: &Path, args: &[&str]) -> std::process::Output {
        let out = SyncCommand::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    let root = tempfile::tempdir().unwrap();
    git(root.path(), &["init", "-q", "-b", "main"]);
    git(root.path(), &["config", "user.name", "MCP Test"]);
    git(root.path(), &["config", "user.email", "test@example.test"]);
    std::fs::write(root.path().join("file"), "initial\n").unwrap();
    git(root.path(), &["add", "file"]);
    git(root.path(), &["commit", "-qm", "initial"]);
    let preview = product_os_vcs_client::bootstrap_dual(root.path(), None).unwrap();
    product_os_vcs_client::bootstrap_dual(
        root.path(),
        preview["preview"]["source_state_id"].as_str(),
    )
    .unwrap();
    std::fs::write(
        root.path().join(".patchwork-client.toml"),
        "schema_version = 1\nmode = \"dual\"\nauthority = \"git\"\n",
    )
    .unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_patchwork-mcp"))
        .arg("--workloom")
        .arg(root.path())
        .arg("--patchwork-bin")
        .arg(env!("CARGO_BIN_EXE_patchwork-mcp"))
        .args(["--enable-coordinator", "--allow-coordinator-local-writes"])
        .env_remove("PATCHWORK_WORKING_DIRECTORY")
        .env_remove("PATCHWORK_BIN")
        .env("PATCHWORK_CAPABILITY_TOKEN", "test-capability-secret")
        .env_remove("PRODUCT_OS_VCS_MODE")
        .env_remove("PRODUCT_OS_VCS_CONFIG")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    send(
        &mut input,
        json!({"jsonrpc":"2.0","id":1,"method":"initialize",
        "params":{"protocolVersion":"2025-06-18","capabilities":{},
            "clientInfo":{"name":"test","version":"1"}}}),
    )
    .await;
    response(&mut output, 1).await;
    send(
        &mut input,
        json!({"jsonrpc":"2.0","method":"notifications/initialized","params":{}}),
    )
    .await;
    async fn call(
        input: &mut ChildStdin,
        output: &mut BufReader<tokio::process::ChildStdout>,
        id: u64,
        name: &str,
        arguments: Value,
    ) -> Value {
        send(
            input,
            json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
            "params":{"name":name,"arguments":arguments}}),
        )
        .await;
        response(output, id).await["structuredContent"].clone()
    }
    let status = call(&mut input, &mut output, 2, "vcs.status", json!({})).await;
    assert_eq!(status["ok"], true, "{status}");
    assert_eq!(
        status["data"],
        product_os_vcs_client::dual_status(root.path()).unwrap()
    );
    let denied = call(
        &mut input,
        &mut output,
        3,
        "vcs.push",
        json!({"idempotency_key":"push"}),
    )
    .await;
    assert_eq!(denied["error"]["code"], "permission_denied");
    let invalid = call(
        &mut input,
        &mut output,
        12,
        "vcs.stage",
        json!({"paths":["../outside"],"idempotency_key":"invalid"}),
    )
    .await;
    assert_eq!(invalid["error"]["code"], "invalid_input");
    let denied = call(
        &mut input,
        &mut output,
        4,
        "vcs.recover",
        json!({"idempotency_key":"recover"}),
    )
    .await;
    assert_eq!(denied["error"]["code"], "permission_denied");
    std::fs::write(root.path().join("file"), "changed\n").unwrap();
    let stage = call(
        &mut input,
        &mut output,
        5,
        "vcs.stage",
        json!({"paths":["file"],"idempotency_key":"stage"}),
    )
    .await;
    assert_eq!(stage["ok"], true, "{stage}");
    let replay = call(
        &mut input,
        &mut output,
        6,
        "vcs.stage",
        json!({"paths":["file"],"idempotency_key":"stage"}),
    )
    .await;
    assert_eq!(replay["replayed"], true, "{replay}");
    let conflict = call(
        &mut input,
        &mut output,
        7,
        "vcs.commit",
        json!({"message":"commit","idempotency_key":"stage"}),
    )
    .await;
    assert_eq!(conflict["error"]["code"], "key_conflict");
    use std::os::unix::fs::PermissionsExt;
    let hook = root.path().join(".git/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\nprintf '%s' \"${PATCHWORK_CAPABILITY_TOKEN-unset}\" > .git/hook-observed\nsleep 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    for id in [8, 9] {
        send(&mut input, json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
            "params":{"name":"vcs.commit","arguments":{"message":"MCP commit","idempotency_key":"commit"}}})).await;
    }
    let mut results = Vec::new();
    for _ in 0..2 {
        let mut line = String::new();
        timeout(Duration::from_secs(30), output.read_line(&mut line))
            .await
            .unwrap()
            .unwrap();
        let message: Value = serde_json::from_str(&line).unwrap();
        results.push(message["result"]["structuredContent"].clone());
    }
    assert!(results.iter().any(|r| r["ok"] == true), "{results:?}");
    assert!(
        results
            .iter()
            .all(|r| r["ok"] == true || r["error"]["code"] == "operation_in_progress"),
        "{results:?}"
    );
    assert_eq!(
        std::fs::read_to_string(root.path().join(".git/hook-observed")).unwrap(),
        "unset"
    );
    let head = git(root.path(), &["rev-parse", "HEAD"]).stdout;
    let replay = call(
        &mut input,
        &mut output,
        13,
        "vcs.commit",
        json!({"message":"MCP commit","idempotency_key":"commit"}),
    )
    .await;
    assert_eq!(replay["replayed"], true, "{replay}");
    assert_eq!(git(root.path(), &["rev-parse", "HEAD"]).stdout, head);
    let status = call(&mut input, &mut output, 10, "vcs.status", json!({})).await;
    assert_eq!(
        status["data"],
        product_os_vcs_client::dual_status(root.path()).unwrap()
    );
    let preview = call(
        &mut input,
        &mut output,
        11,
        "vcs.reconcile_preview",
        json!({}),
    )
    .await;
    assert_eq!(preview["ok"], true, "{preview}");
    drop(input);
    timeout(Duration::from_secs(10), child.wait())
        .await
        .unwrap()
        .unwrap();
}
