//! Map shared runtime settings to provider-specific CLI argv.

#![allow(missing_docs)] // Internal/serde types; see crate docs or API.md.

use serde::{Deserialize, Serialize};

use super::CliProvider;
use crate::llm::execute_chat_extras::ExecuteChatExtras;
use crate::llm::parameters::Parameters;

/// Reasoning / thinking effort for frontier CLI backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningEffort {
    /// Minimal reasoning (fastest).
    Minimal,
    Low,
    Medium,
    High,
    #[serde(alias = "x-high", alias = "x_high")]
    Xhigh,
    Max,
}

impl ReasoningEffort {
    /// Codex `-c model_reasoning_effort=…` value.
    pub fn as_codex_config_value(self) -> &'static str {
        match self {
            Self::Minimal => "minimal",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
        }
    }

    /// Claude `--effort` value.
    pub fn as_claude_value(self) -> &'static str {
        match self {
            Self::Minimal => "low",
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Xhigh => "xhigh",
            Self::Max => "max",
        }
    }
}

/// Codex reasoning summary verbosity (`-c model_reasoning_summary=…`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReasoningSummary {
    None,
    Concise,
    Detailed,
    Auto,
}

impl ReasoningSummary {
    pub fn as_codex_config_value(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Concise => "concise",
            Self::Detailed => "detailed",
            Self::Auto => "auto",
        }
    }
}

/// Append model, reasoning, sandbox, and permission flags before `cli_extra_args`.
pub fn append_cli_runtime_flags(
    provider: CliProvider,
    params: &Parameters,
    extras: &ExecuteChatExtras,
    args: &mut Vec<String>,
) {
    append_model_arg(args, params);

    let effort = extras.reasoning_effort.or(params.reasoning_effort);
    let summary = extras.reasoning_summary.or(params.reasoning_summary);

    match provider {
        CliProvider::Codex => {
            if let Some(effort) = effort {
                push_codex_config(
                    args,
                    "model_reasoning_effort",
                    effort.as_codex_config_value(),
                );
            }
            if let Some(summary) = summary {
                push_codex_config(
                    args,
                    "model_reasoning_summary",
                    summary.as_codex_config_value(),
                );
            }
            if let Some(sandbox) = params.sandbox.as_deref() {
                if let Some(mode) = normalize_codex_sandbox(sandbox) {
                    push_pair_unless_flag_present(args, "--sandbox", mode);
                }
            }
        }
        CliProvider::Claude => {
            if let Some(effort) = effort {
                push_pair_unless_flag_present(args, "--effort", effort.as_claude_value());
            }
            if let Some(mode) = params
                .permission_mode
                .as_deref()
                .map(normalize_claude_permission_mode)
            {
                push_pair_unless_flag_present(args, "--permission-mode", mode);
            }
        }
        CliProvider::Cursor => {
            // cursor-agent has no documented effort flag; model is set via append_model_arg.
        }
    }
}

fn append_model_arg(args: &mut Vec<String>, params: &Parameters) {
    let model = params.model_definition.external_model_name.trim();
    if !model.is_empty() {
        push_pair_unless_flag_present(args, "--model", model);
    }
}

fn push_codex_config(args: &mut Vec<String>, key: &str, value: &str) {
    let entry = format!("{key}={value}");
    if args
        .iter()
        .any(|a| a == &entry || a.strip_prefix(&format!("{key}=")).is_some())
    {
        return;
    }
    if args.iter().any(|a| a == "-c") {
        // A `-c` override for the same key may already exist; do not duplicate.
        let prefix = format!("{key}=");
        if args.iter().any(|a| a.starts_with(&prefix)) {
            return;
        }
    }
    args.push("-c".into());
    args.push(entry);
}

fn push_pair_unless_flag_present(args: &mut Vec<String>, flag: &str, value: &str) {
    if args.contains(&flag.to_string()) {
        return;
    }
    args.push(flag.to_string());
    args.push(value.to_string());
}

pub fn normalize_codex_sandbox(sandbox: &str) -> Option<&'static str> {
    match sandbox.trim().replace('_', "-").as_str() {
        "workspace-write" | "workspace_write" => Some("workspace-write"),
        "read-only" | "readonly" | "read_only" => Some("read-only"),
        "danger-full-access" | "danger_full_access" | "full-access" | "full_access" => {
            Some("danger-full-access")
        }
        _ => None,
    }
}

pub fn normalize_claude_permission_mode(policy: &str) -> &'static str {
    match policy
        .trim()
        .to_ascii_lowercase()
        .replace('_', "-")
        .as_str()
    {
        "never" | "auto" | "bypass" | "bypass-permissions" | "bypasspermissions" => {
            "bypassPermissions"
        }
        "on-request" | "default" => "default",
        "plan" => "plan",
        "accept-edits" | "acceptedits" => "acceptEdits",
        _ => "default",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::model::ModelDefinition;

    fn params_with_effort(effort: ReasoningEffort) -> Parameters {
        let mut p = Parameters::new(ModelDefinition {
            name: "t".into(),
            external_model_name: "sonnet".into(),
            ..Default::default()
        });
        p.reasoning_effort = Some(effort);
        p
    }

    #[test]
    fn codex_maps_effort_and_summary() {
        let mut p = params_with_effort(ReasoningEffort::High);
        p.reasoning_summary = Some(ReasoningSummary::Detailed);
        let mut args = Vec::new();
        append_cli_runtime_flags(
            CliProvider::Codex,
            &p,
            &ExecuteChatExtras::default(),
            &mut args,
        );
        assert!(args.contains(&"-c".to_string()));
        assert!(args.contains(&"model_reasoning_effort=high".to_string()));
        assert!(args.contains(&"model_reasoning_summary=detailed".to_string()));
        assert!(args.contains(&"--model".to_string()));
    }

    #[test]
    fn claude_maps_effort_and_permission_mode() {
        let mut p = params_with_effort(ReasoningEffort::Medium);
        p.permission_mode = Some("bypassPermissions".into());
        let mut args = Vec::new();
        append_cli_runtime_flags(
            CliProvider::Claude,
            &p,
            &ExecuteChatExtras::default(),
            &mut args,
        );
        assert_eq!(
            args.windows(2)
                .find(|w| w[0] == "--effort")
                .map(|w| w[1].as_str()),
            Some("medium")
        );
        assert_eq!(
            args.windows(2)
                .find(|w| w[0] == "--permission-mode")
                .map(|w| w[1].as_str()),
            Some("bypassPermissions")
        );
    }

    #[test]
    fn extras_override_profile_effort() {
        let p = params_with_effort(ReasoningEffort::High);
        let mut extras = ExecuteChatExtras::default();
        extras.reasoning_effort = Some(ReasoningEffort::Low);
        let mut args = Vec::new();
        append_cli_runtime_flags(CliProvider::Claude, &p, &extras, &mut args);
        assert_eq!(
            args.windows(2)
                .find(|w| w[0] == "--effort")
                .map(|w| w[1].as_str()),
            Some("low")
        );
    }

    #[test]
    fn does_not_duplicate_model_flag() {
        let p = params_with_effort(ReasoningEffort::Low);
        let mut args = vec!["--model".into(), "opus".into()];
        append_cli_runtime_flags(
            CliProvider::Claude,
            &p,
            &ExecuteChatExtras::default(),
            &mut args,
        );
        assert_eq!(args.iter().filter(|a| *a == "--model").count(), 1);
    }
}
