use crate::llm::ModelError as Error;
use serde_json::Value;

use super::cli_common::{
    append_runtime_flags, claude_stream_json_stdin, execute_chat_with_cli,
    inference_only_tool_flags, last_user_message, prepare_claude_cli_messages,
    tools_to_claude_allowed, write_structured_schema_temp, CliArgBuilder,
};
use crate::llm::cli::{CliInvocationMode, CliProvider};
use crate::llm::execute_chat_extras::ExecuteChatExtras;
use crate::llm::model::{ChatMessage, Model, ModelImplementation};
use crate::llm::model_response::ModelResponse;
use crate::llm::parameters::{Parameters, StructuredOutputMode};

/// Anthropic Claude Code CLI backend (`claude -p --output-format stream-json`).
pub struct ClaudeCli {
    params: Parameters,
    log_trace: product_os_log_trace::LogTrace,
}

impl ClaudeCli {
    /// Creates a new Claude CLI backend.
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
            &ClaudeCliArgs,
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

struct ClaudeCliArgs;

impl CliArgBuilder for ClaudeCliArgs {
    fn provider(&self) -> CliProvider {
        CliProvider::Claude
    }

    fn build_exec_args(
        &self,
        params: &Parameters,
        messages: &[ChatMessage],
        tools: Option<&[Value]>,
        extras: &ExecuteChatExtras,
    ) -> Result<(Vec<String>, Option<String>, Option<String>), String> {
        let mut args = vec![
            "-p".into(),
            "--verbose".into(),
            "--output-format".into(),
            "stream-json".into(),
            "--include-partial-messages".into(),
        ];

        let cli_messages = prepare_claude_cli_messages(messages);
        if cli_messages.len() > 1 {
            args.push("--input-format".into());
            args.push("stream-json".into());
        }

        args.extend(inference_only_tool_flags(
            CliProvider::Claude,
            params.cli_mode,
        ));
        append_runtime_flags(CliProvider::Claude, params, extras, &mut args);

        if params.cli_mode != CliInvocationMode::InferenceOnly && tools.is_some() {
            args.extend(tools_to_claude_allowed(tools));
        }

        if let Some(spec) = extras
            .structured_output
            .as_ref()
            .or(params.structured_output.as_ref())
        {
            if spec.mode == StructuredOutputMode::JsonSchema {
                if let Some(schema) = &spec.schema {
                    args.push("--json-schema".into());
                    args.push(schema.to_string());
                }
            }
        } else if let Some(schema_path) = write_structured_schema_temp(params, extras)? {
            let bytes = std::fs::read_to_string(&schema_path).map_err(|e| e.to_string())?;
            args.push("--json-schema".into());
            args.push(bytes);
        }

        if let Some(session) = params.cli_session_id.as_ref() {
            args.push("--resume".into());
            args.push(session.clone());
        }

        args.extend(params.cli_extra_args.clone());

        let stdin_payload = if cli_messages.len() > 1 {
            Some(claude_stream_json_stdin(&cli_messages))
        } else {
            None
        };

        let prompt = last_user_message(&cli_messages).unwrap_or_default();
        if stdin_payload.is_none() && !prompt.is_empty() {
            args.push(prompt.clone());
        }

        Ok((args, stdin_payload, Some(prompt)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::cli::ReasoningEffort;
    use crate::llm::execute_chat_extras::ExecuteChatExtras;
    use crate::llm::model::ModelDefinition;
    use crate::llm::parameters::Parameters;

    #[test]
    fn inference_only_puts_prompt_after_tools_flag() {
        let def = ModelDefinition {
            name: "t".into(),
            external_model_name: "sonnet".into(),
            ..Default::default()
        };
        let mut params = Parameters::new(def);
        params.cli_mode = CliInvocationMode::InferenceOnly;
        params.reasoning_effort = Some(ReasoningEffort::High);
        let messages = vec![ChatMessage::user("Reply with exactly: PONG")];
        let (args, stdin, _) = ClaudeCliArgs
            .build_exec_args(&params, &messages, None, &ExecuteChatExtras::default())
            .expect("args");
        assert!(stdin.is_none());
        assert!(args.contains(&"--tools=".into()));
        assert!(args
            .windows(2)
            .any(|w| w[0] == "--effort" && w[1] == "high"));
        assert_eq!(
            args.last().map(String::as_str),
            Some("Reply with exactly: PONG")
        );
    }

    #[test]
    fn system_plus_user_folds_into_single_argv_prompt() {
        let def = ModelDefinition {
            name: "t".into(),
            external_model_name: "haiku".into(),
            ..Default::default()
        };
        let params = Parameters::new(def);
        let messages = vec![
            ChatMessage::system("Emit JSON only."),
            ChatMessage::user("What is the weather?"),
        ];
        let (args, stdin, prompt) = ClaudeCliArgs
            .build_exec_args(&params, &messages, None, &ExecuteChatExtras::default())
            .expect("args");
        assert!(
            stdin.is_none(),
            "system+user should fold to one argv prompt"
        );
        assert!(
            !args.iter().any(|a| a == "--input-format"),
            "single folded message should not use stream-json stdin"
        );
        let prompt = prompt.expect("prompt summary");
        assert!(prompt.contains("Emit JSON only."));
        assert!(prompt.contains("What is the weather?"));
    }

    #[test]
    fn multi_user_turns_use_stream_json_stdin_without_system_role() {
        let def = ModelDefinition {
            name: "t".into(),
            external_model_name: "haiku".into(),
            ..Default::default()
        };
        let params = Parameters::new(def);
        let messages = vec![
            ChatMessage::user("first"),
            ChatMessage::assistant("ack"),
            ChatMessage::user("second"),
        ];
        let (args, stdin, _) = ClaudeCliArgs
            .build_exec_args(&params, &messages, None, &ExecuteChatExtras::default())
            .expect("args");
        assert!(args.iter().any(|a| a == "--input-format"));
        let stdin = stdin.expect("multi-turn uses stdin");
        assert!(!stdin.contains("\"role\":\"system\""));
        assert!(stdin.contains("\"type\":\"assistant\""));
        assert!(stdin.contains("\"type\":\"user\""));
    }
}

impl ModelImplementation for ClaudeCli {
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
