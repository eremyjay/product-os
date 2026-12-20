use crate::llm::ModelError as Error;
use serde_json::Value;

use super::cli_common::{
    append_runtime_flags, execute_chat_with_cli, inference_only_tool_flags, last_user_message,
    CliArgBuilder,
};
use crate::llm::cli::{CliInvocationMode, CliProvider};
use crate::llm::execute_chat_extras::ExecuteChatExtras;
use crate::llm::model::{ChatMessage, Model, ModelImplementation};
use crate::llm::model_response::ModelResponse;
use crate::llm::parameters::Parameters;

/// Cursor agent CLI backend (`cursor-agent -p --output-format stream-json`).
pub struct CursorCli {
    params: Parameters,
    log_trace: product_os_log_trace::LogTrace,
}

impl CursorCli {
    /// Creates a new Cursor CLI backend.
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
            &CursorCliArgs,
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

struct CursorCliArgs;

impl CliArgBuilder for CursorCliArgs {
    fn provider(&self) -> CliProvider {
        CliProvider::Cursor
    }

    fn build_exec_args(
        &self,
        params: &Parameters,
        messages: &[ChatMessage],
        _tools: Option<&[Value]>,
        _extras: &ExecuteChatExtras,
    ) -> Result<(Vec<String>, Option<String>, Option<String>), String> {
        let mut args = vec![
            "-p".into(),
            "--output-format".into(),
            "stream-json".into(),
            "--stream-partial-output".into(),
        ];

        if params.cli_mode == CliInvocationMode::AgentDelegate {
            args.retain(|a| a != "--mode" && a != "ask");
            args.push("--force".into());
            args.push("--trust".into());
        } else {
            args.extend(inference_only_tool_flags(
                CliProvider::Cursor,
                params.cli_mode,
            ));
        }

        append_runtime_flags(CliProvider::Cursor, params, _extras, &mut args);

        if let Some(dir) = params.cli_working_dir.as_ref() {
            args.push("--workspace".into());
            args.push(dir.display().to_string());
        }

        if let Some(session) = params.cli_session_id.as_ref() {
            args.push("--resume".into());
            args.push(session.clone());
        }

        args.extend(params.cli_extra_args.clone());

        let prompt = last_user_message(messages).unwrap_or_default();
        if !prompt.is_empty() {
            args.push(prompt.clone());
        }

        Ok((args, None, Some(prompt)))
    }
}

impl ModelImplementation for CursorCli {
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
