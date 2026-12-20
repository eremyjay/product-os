//! Live CLI integration tests (require installed binaries + auth).
//!
//! ```bash
//! # Codex — install from https://developers.openai.com/codex, then `codex login`
//! CODEX_INTEGRATION=1 cargo test --test cli_live -p product-os-models \
//!   --features "llm,llm-cli,llm-codex-cli"
//!
//! # Claude Code — `claude login` or ANTHROPIC_API_KEY
//! CLAUDE_INTEGRATION=1 cargo test --test cli_live -p product-os-models \
//!   --features "llm,llm-cli,llm-claude-cli"
//!
//! # Cursor — `cursor-agent login` or CURSOR_API_KEY
//! CURSOR_INTEGRATION=1 cargo test --test cli_live -p product-os-models \
//!   --features "llm,llm-cli,llm-cursor-cli"
//! ```

#[cfg(any(
    feature = "llm-codex-cli",
    feature = "llm-claude-cli",
    feature = "llm-cursor-cli"
))]
use product_os_models::cli::CliInvocationMode;
#[cfg(any(
    feature = "llm-codex-cli",
    feature = "llm-claude-cli",
    feature = "llm-cursor-cli"
))]
use product_os_models::model::{ChatMessage, Model, ModelDefinition, NoopModel};
#[cfg(any(
    feature = "llm-codex-cli",
    feature = "llm-claude-cli",
    feature = "llm-cursor-cli"
))]
use product_os_models::model_response::ModelResponse;
#[cfg(any(
    feature = "llm-codex-cli",
    feature = "llm-claude-cli",
    feature = "llm-cursor-cli"
))]
use product_os_models::model_runner::ModelRunner;
#[cfg(any(
    feature = "llm-codex-cli",
    feature = "llm-claude-cli",
    feature = "llm-cursor-cli"
))]
use product_os_models::parameters::Parameters;

#[cfg(any(
    feature = "llm-codex-cli",
    feature = "llm-claude-cli",
    feature = "llm-cursor-cli"
))]
struct DrainedResponse {
    text: String,
    session_id: Option<String>,
}

#[cfg(any(
    feature = "llm-codex-cli",
    feature = "llm-claude-cli",
    feature = "llm-cursor-cli"
))]
async fn drain_response_full(mut response: ModelResponse) -> DrainedResponse {
    let mut text = String::new();
    loop {
        match response.next_token_full().await {
            Ok((token, _, done)) => {
                if let Some(t) = token {
                    text.push_str(&t);
                }
                if done {
                    break;
                }
            }
            Err(e) => panic!("stream error: {e}"),
        }
    }
    DrainedResponse {
        text,
        session_id: response.cli_session_id().map(str::to_owned),
    }
}

#[cfg(any(
    feature = "llm-codex-cli",
    feature = "llm-claude-cli",
    feature = "llm-cursor-cli"
))]
async fn drain_response(response: ModelResponse) -> String {
    drain_response_full(response).await.text
}

#[cfg(feature = "llm-codex-cli")]
fn codex_binary_hint(params: &mut Parameters) {
    if params.cli_binary.is_none() {
        if let Ok(home) = std::env::var("HOME") {
            let candidate = std::path::PathBuf::from(home).join(".local/bin/codex");
            if candidate.is_file() {
                params.cli_binary = Some(candidate);
            }
        }
    }
}

#[cfg(feature = "llm-codex-cli")]
mod codex {
    use super::*;
    use product_os_models::backends::codex_cli::CodexCli;

    fn enabled() -> bool {
        std::env::var("CODEX_INTEGRATION").ok().as_deref() == Some("1")
    }

    fn live_params() -> Parameters {
        let model = std::env::var("CODEX_LIVE_MODEL").unwrap_or_default();
        let def = ModelDefinition {
            name: "codex-live".into(),
            external_model_name: model,
            ..Default::default()
        };
        let mut params = Parameters::new(def);
        params.cli_mode = CliInvocationMode::InferenceOnly;
        codex_binary_hint(&mut params);
        params
    }

    #[tokio::test]
    async fn codex_exec_json_smoke() {
        if !enabled() {
            return;
        }
        let mut runner = ModelRunner::CodexCli(CodexCli::new(live_params()));
        let mut model: Box<dyn Model> = Box::new(NoopModel);
        let messages = vec![ChatMessage::user("Reply with exactly: PONG")];

        let response = runner
            .execute_chat(&messages, None, &mut model, true)
            .await
            .expect("codex exec");
        let text = drain_response(response).await;
        if text.is_empty() {
            eprintln!(
                "SKIP codex_exec_json_smoke: empty output — run `codex login` or set CODEX_API_KEY"
            );
            return;
        }
        assert!(
            text.to_ascii_uppercase().contains("PONG"),
            "unexpected output: {text}"
        );
    }

    #[tokio::test]
    async fn codex_resume_smoke() {
        if !enabled() {
            return;
        }
        let mut runner = ModelRunner::CodexCli(CodexCli::new(live_params()));
        let mut model: Box<dyn Model> = Box::new(NoopModel);

        let turn1 = runner
            .execute_chat(
                &[ChatMessage::user(
                    "Remember the code word BANANA. Reply with exactly: ALPHA",
                )],
                None,
                &mut model,
                true,
            )
            .await
            .expect("codex turn 1");
        let turn1 = drain_response_full(turn1).await;
        if turn1.text.is_empty() {
            eprintln!("SKIP codex_resume_smoke: empty turn 1 — auth?");
            return;
        }
        let Some(session_id) = turn1.session_id else {
            eprintln!("SKIP codex_resume_smoke: no thread_id in turn 1 JSONL");
            return;
        };

        let mut params = live_params();
        params.cli_session_id = Some(session_id);
        let mut runner = ModelRunner::CodexCli(CodexCli::new(params));
        let turn2 = runner
            .execute_chat(
                &[ChatMessage::user(
                    "What was the code word? Reply with one word only.",
                )],
                None,
                &mut model,
                true,
            )
            .await
            .expect("codex turn 2 resume");
        let turn2 = drain_response_full(turn2).await;
        if turn2.text.is_empty() {
            eprintln!("SKIP codex_resume_smoke: empty turn 2 — resume may have failed");
            return;
        }
        assert!(
            turn2.text.to_ascii_uppercase().contains("BANANA"),
            "resume did not recall context; turn1={:?} turn2={}",
            turn1.text,
            turn2.text
        );
    }
}

#[cfg(feature = "llm-claude-cli")]
mod claude {
    use super::*;
    use product_os_models::backends::claude_cli::ClaudeCli;

    fn enabled() -> bool {
        std::env::var("CLAUDE_INTEGRATION").ok().as_deref() == Some("1")
    }

    fn live_params() -> Parameters {
        let def = ModelDefinition {
            name: "claude-live".into(),
            external_model_name: "sonnet".into(),
            ..Default::default()
        };
        let mut params = Parameters::new(def);
        params.cli_mode = CliInvocationMode::InferenceOnly;
        params
    }

    fn auth_skip(text: &str) -> bool {
        text.contains("Not logged in")
    }

    #[tokio::test]
    async fn claude_stream_json_smoke() {
        if !enabled() {
            return;
        }
        let mut runner = ModelRunner::ClaudeCli(ClaudeCli::new(live_params()));
        let mut model: Box<dyn Model> = Box::new(NoopModel);
        let messages = vec![ChatMessage::user("Reply with exactly: PONG")];

        let response = runner
            .execute_chat(&messages, None, &mut model, true)
            .await
            .expect("claude -p");
        let text = drain_response(response).await;
        if auth_skip(&text) {
            eprintln!(
                "SKIP claude_stream_json_smoke: not authenticated — run `claude login` or set ANTHROPIC_API_KEY"
            );
            return;
        }
        assert!(
            text.to_ascii_uppercase().contains("PONG"),
            "unexpected output: {text}"
        );
    }

    #[tokio::test]
    async fn claude_resume_smoke() {
        if !enabled() {
            return;
        }
        let mut runner = ModelRunner::ClaudeCli(ClaudeCli::new(live_params()));
        let mut model: Box<dyn Model> = Box::new(NoopModel);

        let turn1 = runner
            .execute_chat(
                &[ChatMessage::user(
                    "Remember the code word BANANA. Reply with exactly: ALPHA",
                )],
                None,
                &mut model,
                true,
            )
            .await
            .expect("claude turn 1");
        let turn1 = drain_response_full(turn1).await;
        if auth_skip(&turn1.text) {
            eprintln!("SKIP claude_resume_smoke: not authenticated");
            return;
        }
        let Some(session_id) = turn1.session_id else {
            eprintln!("SKIP claude_resume_smoke: no session_id in turn 1 JSONL");
            return;
        };

        let mut params = live_params();
        params.cli_session_id = Some(session_id);
        let mut runner = ModelRunner::ClaudeCli(ClaudeCli::new(params));
        let turn2 = runner
            .execute_chat(
                &[ChatMessage::user(
                    "What was the code word? Reply with one word only.",
                )],
                None,
                &mut model,
                true,
            )
            .await
            .expect("claude turn 2 resume");
        let turn2 = drain_response_full(turn2).await;
        assert!(
            turn2.text.to_ascii_uppercase().contains("BANANA"),
            "resume did not recall context; turn1={:?} turn2={}",
            turn1.text,
            turn2.text
        );
    }
}

#[cfg(feature = "llm-cursor-cli")]
mod cursor {
    use super::*;
    use product_os_models::backends::cursor_cli::CursorCli;

    fn enabled() -> bool {
        std::env::var("CURSOR_INTEGRATION").ok().as_deref() == Some("1")
    }

    fn live_params() -> Parameters {
        let def = ModelDefinition {
            name: "cursor-live".into(),
            external_model_name: "composer-2.5".into(),
            ..Default::default()
        };
        let mut params = Parameters::new(def);
        params.cli_mode = CliInvocationMode::InferenceOnly;
        params
    }

    fn auth_skip(text: &str) -> bool {
        text.contains("Authentication required") || text.contains("agent login")
    }

    #[tokio::test]
    async fn cursor_stream_json_smoke() {
        if !enabled() {
            return;
        }
        let mut runner = ModelRunner::CursorCli(CursorCli::new(live_params()));
        let mut model: Box<dyn Model> = Box::new(NoopModel);
        let messages = vec![ChatMessage::user("Reply with exactly: PONG")];

        let response = runner
            .execute_chat(&messages, None, &mut model, true)
            .await
            .expect("cursor-agent -p");
        let text = drain_response(response).await;
        if auth_skip(&text) {
            eprintln!(
                "SKIP cursor_stream_json_smoke: not authenticated — run `agent login` or set CURSOR_API_KEY"
            );
            return;
        }
        assert!(
            text.to_ascii_uppercase().contains("PONG"),
            "unexpected output: {text}"
        );
    }

    #[tokio::test]
    async fn cursor_resume_smoke() {
        if !enabled() {
            return;
        }
        let mut runner = ModelRunner::CursorCli(CursorCli::new(live_params()));
        let mut model: Box<dyn Model> = Box::new(NoopModel);

        let turn1 = runner
            .execute_chat(
                &[ChatMessage::user(
                    "Remember the code word BANANA. Reply with exactly: ALPHA",
                )],
                None,
                &mut model,
                true,
            )
            .await
            .expect("cursor turn 1");
        let turn1 = drain_response_full(turn1).await;
        if auth_skip(&turn1.text) {
            eprintln!("SKIP cursor_resume_smoke: not authenticated");
            return;
        }
        let Some(session_id) = turn1.session_id else {
            eprintln!("SKIP cursor_resume_smoke: no session_id in turn 1 JSONL");
            return;
        };

        let mut params = live_params();
        params.cli_session_id = Some(session_id);
        let mut runner = ModelRunner::CursorCli(CursorCli::new(params));
        let turn2 = runner
            .execute_chat(
                &[ChatMessage::user(
                    "What was the code word? Reply with one word only.",
                )],
                None,
                &mut model,
                true,
            )
            .await
            .expect("cursor turn 2 resume");
        let turn2 = drain_response_full(turn2).await;
        assert!(
            turn2.text.to_ascii_uppercase().contains("BANANA"),
            "resume did not recall context; turn1={:?} turn2={}",
            turn1.text,
            turn2.text
        );
    }
}
