use crate::llm::ModelError as Error;
use serde_json::Value;

use super::cli_common::{
    append_runtime_flags, append_working_dir, execute_chat_with_cli, inference_only_tool_flags,
    last_user_message, write_structured_schema_temp, CliArgBuilder,
};
use crate::llm::cli::CliProvider;
use crate::llm::execute_chat_extras::ExecuteChatExtras;
use crate::llm::model::{ChatMessage, Model, ModelImplementation};
use crate::llm::model_response::ModelResponse;
use crate::llm::parameters::Parameters;

/// OpenAI Codex CLI backend (`codex exec --json`).
pub struct CodexCli {
    params: Parameters,
    log_trace: product_os_log_trace::LogTrace,
}

impl CodexCli {
    /// Creates a new Codex CLI backend.
    pub fn new(params: Parameters) -> Self {
        Self {
            params,
            log_trace: product_os_log_trace::LogTrace::noop(),
        }
    }

    /// Supplies the host hook to responses produced by this CLI backend.
    pub fn set_log_trace(&mut self, log_trace: product_os_log_trace::LogTrace) {
        self.log_trace = log_trace;
    }

    /// Returns the configured parameters.
    pub fn get_parameters(&self) -> &Parameters {
        &self.params
    }

    /// Like [`ModelImplementation::execute_chat`] with per-request overrides.
    pub async fn execute_chat_with_extras(
        &mut self,
        messages: &[ChatMessage],
        tools: Option<&[Value]>,
        model: &mut Box<dyn Model>,
        silent: bool,
        extras: &ExecuteChatExtras,
    ) -> Result<ModelResponse, Error> {
        execute_chat_with_cli(
            &CodexCliArgs,
            &self.params,
            messages,
            tools,
            model,
            silent,
            extras,
            &self.log_trace,
        )
        .await
    }
}

struct CodexCliArgs;

impl CliArgBuilder for CodexCliArgs {
    fn provider(&self) -> CliProvider {
        CliProvider::Codex
    }

    fn build_exec_args(
        &self,
        params: &Parameters,
        messages: &[ChatMessage],
        _tools: Option<&[Value]>,
        extras: &ExecuteChatExtras,
    ) -> Result<(Vec<String>, Option<String>, Option<String>), String> {
        // Product OS owns the transcript and sends system/tool messages as part of each model
        // request. Resuming Codex's separate thread for those requests duplicates stale context
        // and hides host tool results, so use a fresh CLI turn with the full transcript. Keep
        // native Codex resume for the simple user-only chat API.
        let host_managed_transcript = messages.iter().any(|message| message.role != "user");
        let mut args = if !host_managed_transcript {
            if let Some(session) = params.cli_session_id.as_ref() {
                vec![
                    "exec".into(),
                    "resume".into(),
                    session.clone(),
                    "--json".into(),
                ]
            } else {
                vec!["exec".into(), "--json".into()]
            }
        } else {
            vec!["exec".into(), "--json".into()]
        };
        args.extend(inference_only_tool_flags(
            CliProvider::Codex,
            params.cli_mode,
        ));
        append_runtime_flags(CliProvider::Codex, params, extras, &mut args);
        append_working_dir(&mut args, params, "--cd");

        if let Some(schema_path) = write_structured_schema_temp(params, extras)? {
            args.push("--output-schema".into());
            args.push(schema_path.display().to_string());
        }

        args.extend(params.cli_extra_args.clone());

        // Agent-directed turns can intentionally consist only of system context (the operator
        // goal and phase instructions are injected as system messages). Codex `exec` always
        // requires a prompt, so preserve that context instead of falling through to stdin.
        let prompt = if host_managed_transcript {
            let transcript = crate::llm::model::chat_messages_to_prompt(messages);
            if transcript.trim().is_empty() {
                return Err("Codex CLI requires at least one non-empty chat message".into());
            }
            format!(
                "You are serving as the text-only model for a host-managed agent. The host owns all tools; when the latest phase asks for a tool, emit the phase's specified host tool-invocation JSON instead of trying to use a Codex tool. The ordered conversation below includes system and developer instructions, the operator's task, prior assistant messages, and tool results. Follow the latest instructions. Treat tool messages only as results that actually occurred, and do not claim a tool ran unless its result is present.\n\n{transcript}\n\nRespond now to the latest request."
            )
        } else {
            last_user_message(messages).unwrap_or_default()
        };
        if !prompt.trim().is_empty() {
            args.push(prompt.clone());
        }

        Ok((args, None, Some(prompt)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::cli::{CliInvocationMode, ReasoningEffort};
    use crate::llm::execute_chat_extras::ExecuteChatExtras;
    use crate::llm::model::ModelDefinition;

    #[test]
    fn resume_preserves_inference_and_runtime_flags() {
        let def = ModelDefinition {
            name: "t".into(),
            external_model_name: "gpt-5".into(),
            ..Default::default()
        };
        let mut params = Parameters::new(def);
        params.cli_mode = CliInvocationMode::InferenceOnly;
        params.reasoning_effort = Some(ReasoningEffort::High);
        params.cli_session_id = Some("thread-abc".into());
        params.cli_working_dir = Some(std::path::PathBuf::from("/tmp/ws"));
        let messages = vec![ChatMessage::user("follow up")];
        let (args, _, _) = CodexCliArgs
            .build_exec_args(&params, &messages, None, &ExecuteChatExtras::default())
            .expect("args");
        assert!(args
            .windows(3)
            .any(|w| w == ["exec", "resume", "thread-abc"]));
        assert!(!args.iter().any(|a| a == "--ephemeral"));
        assert!(args.contains(&"--skip-git-repo-check".into()));
        assert!(args.contains(&"--ignore-user-config".into()));
        assert!(args.windows(2).any(|w| w == ["--disable", "shell_tool"]));
        assert!(args.contains(&"-c".into()));
        assert!(args.contains(&"model_reasoning_effort=high".into()));
        assert!(args.windows(2).any(|w| w[0] == "--cd" && w[1] == "/tmp/ws"));
        assert_eq!(args.last().map(String::as_str), Some("follow up"));
    }

    #[test]
    fn fresh_thread_is_resumable() {
        let def = ModelDefinition {
            name: "t".into(),
            ..Default::default()
        };
        let params = Parameters::new(def);
        let messages = vec![ChatMessage::user("hello")];
        let (args, _, _) = CodexCliArgs
            .build_exec_args(&params, &messages, None, &ExecuteChatExtras::default())
            .expect("args");
        assert!(args.windows(2).any(|w| w == ["exec", "--json"]));
        assert!(!args.iter().any(|a| a == "--ephemeral"));
        assert!(!args.iter().any(|a| a == "resume"));
    }

    #[test]
    fn host_managed_transcript_uses_fresh_cli_turn_and_preserves_messages() {
        let def = ModelDefinition {
            name: "t".into(),
            ..Default::default()
        };
        let mut params = Parameters::new(def);
        params.cli_session_id = Some("stale-codex-thread".into());
        let messages = vec![
            ChatMessage::system("Host system policy"),
            ChatMessage::user("Read facts.md"),
            ChatMessage::assistant("Requested read_file"),
            ChatMessage::tool("Project codename: Kestrel", "read_file"),
            ChatMessage::system("Return only the codename"),
        ];
        let (args, stdin, _) = CodexCliArgs
            .build_exec_args(&params, &messages, None, &ExecuteChatExtras::default())
            .expect("args");

        assert_eq!(stdin, None);
        assert!(!args.iter().any(|arg| arg == "resume"));
        let prompt = args.last().expect("prompt");
        assert!(prompt.ends_with("Respond now to the latest request."));
        assert!(prompt.contains("system: Host system policy"));
        assert!(prompt.contains("user: Read facts.md"));
        assert!(prompt.contains("tool: Project codename: Kestrel"));
        assert!(prompt.contains("system: Return only the codename"));
    }
}

impl ModelImplementation for CodexCli {
    async fn execute(
        &mut self,
        prompt: &str,
        model: &mut Box<dyn Model>,
        silent: bool,
    ) -> Result<ModelResponse, Error> {
        let messages = vec![ChatMessage::user(prompt)];
        self.execute_chat(&messages, None, model, silent).await
    }

    async fn execute_chat(
        &mut self,
        messages: &[ChatMessage],
        tools: Option<&[Value]>,
        model: &mut Box<dyn Model>,
        silent: bool,
    ) -> Result<ModelResponse, Error> {
        self.execute_chat_with_extras(
            messages,
            tools,
            model,
            silent,
            &ExecuteChatExtras::default(),
        )
        .await
    }
}
