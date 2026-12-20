#![cfg(feature = "llm-cli")]

use product_os_models::llm::cli::parsers::{parse_cli_line, CliParseState, CliToolLifecyclePhase};
use product_os_models::llm::cli::CliProvider;

#[test]
fn codex_agent_message_completed_emits_text() {
    let line =
        r#"{"type":"item.completed","item":{"id":"item_0","type":"agent_message","text":"hello"}}"#;
    let mut state = CliParseState::default();
    let frame = parse_cli_line(CliProvider::Codex, line, &mut state);
    assert_eq!(frame.text_delta.as_deref(), Some("hello"));
    assert!(!frame.done);
}

#[test]
fn codex_turn_completed_marks_done_with_usage() {
    let line = r#"{"type":"turn.completed","usage":{"input_tokens":10,"output_tokens":5,"cached_input_tokens":0}}"#;
    let mut state = CliParseState::default();
    let frame = parse_cli_line(CliProvider::Codex, line, &mut state);
    assert!(frame.done);
    assert_eq!(frame.usage.as_ref().and_then(|u| u.prompt_tokens), Some(10));
    assert_eq!(
        frame.usage.as_ref().and_then(|u| u.completion_tokens),
        Some(5)
    );
}

#[test]
fn claude_stream_event_text_delta() {
    let line = r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}}"#;
    let mut state = CliParseState::default();
    let frame = parse_cli_line(CliProvider::Claude, line, &mut state);
    assert_eq!(frame.text_delta.as_deref(), Some("Hi"));
}

#[test]
fn claude_system_init_is_ignored() {
    let line = r#"{"type":"system","subtype":"init","session_id":"sess-1","tools":[]}"#;
    let mut state = CliParseState::default();
    let frame = parse_cli_line(CliProvider::Claude, line, &mut state);
    assert!(frame.text_delta.is_none());
    assert!(!frame.done);
}

#[test]
fn claude_result_completed_marks_done_with_usage() {
    let line = r#"{"type":"result","subtype":"success","is_error":false,"duration_ms":100,"duration_api_ms":50,"num_turns":1,"result":"ok","session_id":"sess-1","usage":{"input_tokens":42,"output_tokens":7,"cache_read_input_tokens":0}}"#;
    let mut state = CliParseState::default();
    let frame = parse_cli_line(CliProvider::Claude, line, &mut state);
    assert!(frame.done);
    assert_eq!(frame.usage.as_ref().and_then(|u| u.prompt_tokens), Some(42));
    assert_eq!(
        frame.usage.as_ref().and_then(|u| u.completion_tokens),
        Some(7)
    );
}

#[test]
fn claude_assistant_message_emits_text() {
    let line = r#"{"type":"assistant","message":{"content":[{"type":"text","text":"PONG"}]},"session_id":"sess-1"}"#;
    let mut state = CliParseState::default();
    let frame = parse_cli_line(CliProvider::Claude, line, &mut state);
    assert_eq!(frame.text_delta.as_deref(), Some("PONG"));
}

#[test]
fn cursor_assistant_message_emits_text() {
    let line = r#"{"type":"assistant","content":"done"}"#;
    let mut state = CliParseState::default();
    let frame = parse_cli_line(CliProvider::Cursor, line, &mut state);
    assert_eq!(frame.text_delta.as_deref(), Some("done"));
}

#[test]
fn cursor_stream_partial_output_accumulates() {
    let mut state = CliParseState::default();
    let lines = [
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"P"}]}}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"ONG"}]}}"#,
        r#"{"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"PONG"}]}}"#,
    ];
    let mut out = String::new();
    for line in lines {
        let frame = parse_cli_line(CliProvider::Cursor, line, &mut state);
        if let Some(t) = frame.text_delta {
            out.push_str(&t);
        }
    }
    assert_eq!(out, "PONG");
}

#[test]
fn claude_assistant_tool_use_emits_lifecycle_started() {
    let line = r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"tu_1","name":"Bash","input":{"command":"ls"}}]}}"#;
    let mut state = CliParseState::default();
    let frame = parse_cli_line(CliProvider::Claude, line, &mut state);
    assert_eq!(frame.tool_lifecycle.len(), 1);
    assert_eq!(
        frame.tool_lifecycle[0].phase,
        CliToolLifecyclePhase::Started
    );
    assert_eq!(frame.tool_lifecycle[0].name, "Bash");
}

#[test]
fn claude_user_tool_result_emits_lifecycle_completed() {
    let line = r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"tu_1","content":"ok"}]}}"#;
    let mut state = CliParseState::default();
    let frame = parse_cli_line(CliProvider::Claude, line, &mut state);
    assert_eq!(frame.tool_lifecycle.len(), 1);
    assert_eq!(
        frame.tool_lifecycle[0].phase,
        CliToolLifecyclePhase::Completed
    );
    assert_eq!(
        frame.tool_lifecycle[0].output_preview.as_deref(),
        Some("ok")
    );
}

#[test]
fn codex_command_execution_completed_emits_lifecycle() {
    let line = r#"{"type":"item.completed","item":{"id":"item_1","type":"command_execution","command":"ls","aggregated_output":"a\nb"}}"#;
    let mut state = CliParseState::default();
    let frame = parse_cli_line(CliProvider::Codex, line, &mut state);
    assert_eq!(frame.tool_lifecycle.len(), 1);
    assert_eq!(
        frame.tool_lifecycle[0].phase,
        CliToolLifecyclePhase::Completed
    );
    assert_eq!(frame.tool_lifecycle[0].name, "ls");
}
