//! Subprocess smoke test for the compiled TypeScript extension example.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{json, Value as JsonValue};

fn base_bin() -> PathBuf {
    if let Ok(p) = std::env::var("CARGO_BIN_EXE_product_os_mcp_base") {
        return p.into();
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let target_dir = std::env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| manifest.join("target"));
    let profile = std::env::var("CARGO_PROFILE").unwrap_or_else(|_| "debug".into());
    target_dir.join(profile).join("product-os-mcp-base")
}

fn config_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples/typescript-extension/mcp-base.prod.config.json")
}

fn built_handler() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples/typescript-extension/ts-process-built/dist/handler.js")
}

fn built_child() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples/typescript-extension/ts-mcp-child-built/dist/server.js")
}

fn write_rpc(w: &mut impl Write, v: &JsonValue) {
    let mut s = serde_json::to_string(v).unwrap();
    s.push('\n');
    w.write_all(s.as_bytes()).unwrap();
    w.flush().unwrap();
}

fn read_until_id(reader: &mut impl BufRead, want: u64) -> JsonValue {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).expect("stdout");
        if n == 0 {
            panic!("eof waiting for id {want}");
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || !trimmed.starts_with('{') {
            continue;
        }
        let v: JsonValue = serde_json::from_str(trimmed).unwrap();
        if v.get("id").and_then(|x| x.as_u64()) == Some(want) {
            if let Some(err) = v.get("error") {
                panic!("rpc error: {err}");
            }
            return v.get("result").cloned().expect("result");
        }
    }
}

#[test]
fn typescript_prod_example_stdio_smoke() {
    if !built_handler().is_file() || !built_child().is_file() {
        eprintln!(
            "skip typescript_prod_example_stdio_smoke: run \
             `npm install && npm run build` in examples/typescript-extension first"
        );
        return;
    }

    let bin = base_bin();
    assert!(
        bin.exists(),
        "build product-os-mcp-base first: {}",
        bin.display()
    );

    let mut child = Command::new(&bin)
        .arg("--config")
        .arg(config_path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn base");

    let stdin = child.stdin.as_mut().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    write_rpc(
        stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"}
            }
        }),
    );
    let init = read_until_id(&mut reader, 1);
    assert_eq!(init["serverInfo"]["name"], "typescript-extension-example");

    write_rpc(
        stdin,
        &json!({"jsonrpc":"2.0","method":"notifications/initialized","params":{}}),
    );

    write_rpc(
        stdin,
        &json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}),
    );
    let tools = read_until_id(&mut reader, 2);
    let names: Vec<String> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t.get("name").and_then(|n| n.as_str()).map(str::to_string))
        .collect();
    assert!(names.iter().any(|n| n == "ts_greet"));
    assert!(names.iter().any(|n| n == "mcp__ts-tools__reverse"));

    write_rpc(
        stdin,
        &json!({
            "jsonrpc":"2.0",
            "id":3,
            "method":"tools/call",
            "params":{"name":"ts_greet","arguments":{"name":"Ada"}}
        }),
    );
    let greet = read_until_id(&mut reader, 3);
    let greet_text = greet["content"][0]["text"].as_str().unwrap();
    assert!(greet_text.contains("Hello, Ada, from TypeScript (built)"));

    write_rpc(
        stdin,
        &json!({
            "jsonrpc":"2.0",
            "id":4,
            "method":"tools/call",
            "params":{"name":"mcp__ts-tools__reverse","arguments":{"text":"hello"}}
        }),
    );
    let reverse = read_until_id(&mut reader, 4);
    assert_eq!(reverse["content"][0]["text"].as_str().unwrap(), "olleh");

    let _ = stdin;
    let _ = child.wait();
}
