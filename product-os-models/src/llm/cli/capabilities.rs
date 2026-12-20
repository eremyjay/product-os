use serde::{Deserialize, Serialize};

use super::super::parameters::{StructuredOutputSpec, StructuredOutputSupport};

/// Which external CLI provider this backend talks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CliProvider {
    /// OpenAI Codex CLI (`codex exec --json`).
    Codex,
    /// Anthropic Claude Code CLI (`claude -p --output-format stream-json`).
    Claude,
    /// Cursor agent CLI (`cursor-agent -p --output-format stream-json`).
    Cursor,
}

impl CliProvider {
    /// Default binary name on `PATH`.
    pub fn default_binary_name(self) -> &'static str {
        match self {
            CliProvider::Codex => "codex",
            CliProvider::Claude => "claude",
            CliProvider::Cursor => "cursor-agent",
        }
    }

    /// Alternate binary names tried when the default is missing.
    pub fn binary_fallbacks(self) -> &'static [&'static str] {
        match self {
            CliProvider::Codex => &[],
            CliProvider::Claude => &[],
            CliProvider::Cursor => &["agent", "cursor"],
        }
    }

    /// Structured-output support for inference-only mode.
    pub fn structured_output_support(self) -> StructuredOutputSupport {
        match self {
            CliProvider::Codex | CliProvider::Claude | CliProvider::Cursor => {
                StructuredOutputSupport::json_and_schema()
            }
        }
    }

    /// Whether native HTTP tools can be forwarded in inference-only mode.
    pub fn supports_native_tools_in_inference_mode(self) -> bool {
        match self {
            CliProvider::Codex => false,
            CliProvider::Claude => true,
            CliProvider::Cursor => false,
        }
    }
}

/// How the CLI subprocess is invoked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CliInvocationMode {
    /// Chat completion only; disable the CLI's own tool loop where possible.
    #[default]
    InferenceOnly,
    /// Full agent delegation — external CLI owns tools and reasoning.
    AgentDelegate,
}

impl CliInvocationMode {
    /// Serde alias used in agent YAML (`inference_only` / `agent_delegate`).
    pub fn from_config_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "inference_only" | "inference-only" | "inference" => {
                Some(CliInvocationMode::InferenceOnly)
            }
            "agent_delegate" | "agent-delegate" | "delegate" => {
                Some(CliInvocationMode::AgentDelegate)
            }
            _ => None,
        }
    }
}

/// Validate structured output + tools for a CLI profile.
pub fn validate_cli_capabilities(
    provider: CliProvider,
    mode: CliInvocationMode,
    structured: Option<&StructuredOutputSpec>,
    native_tools: bool,
) -> Result<(), String> {
    if mode == CliInvocationMode::AgentDelegate && native_tools {
        return Err(
            "native_tools must be false when cli_mode is agent_delegate (CLI owns tools)".into(),
        );
    }
    if let Some(spec) = structured {
        let support = provider.structured_output_support();
        if !support.supports(spec) {
            return Err(format!(
                "structured output {:?} not supported for {:?} CLI",
                spec.mode, provider
            ));
        }
    }
    if mode == CliInvocationMode::InferenceOnly
        && native_tools
        && !provider.supports_native_tools_in_inference_mode()
    {
        return Err(format!(
            "native_tools is not supported for {:?} in inference_only mode; use fenced tool-invoke",
            provider
        ));
    }
    Ok(())
}
