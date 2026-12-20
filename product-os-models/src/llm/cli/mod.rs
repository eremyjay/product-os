//! Subprocess CLI backends for frontier model CLIs (Codex, Claude, Cursor).
//!
//! Spawns external binaries, reads JSONL/NDJSON from stdout, and feeds
//! [`crate::llm::model_response::ModelResponse`] streaming drains.

/// CLI authentication status, classification, and login helpers.
pub mod auth;
/// CLI capability probes and provider identity.
pub mod capabilities;
/// Incremental JSONL stdout parser for CLI subprocesses.
pub mod jsonl_stream;
/// Provider-specific line parsers and parse state.
pub mod parsers;
/// Mapped CLI runtime flags (reasoning effort, sandbox, permissions).
pub mod runtime_flags;
/// Subprocess spawn helpers and environment wiring.
pub mod subprocess;

pub use auth::{
    api_key_from_env, check_cli_auth_status, classify_cli_auth_failure,
    classify_cli_auth_failure_message, poll_cli_auth_until, resolve_cli_binary,
    spawn_interactive_cli_login, try_api_key_login, CliAuthFailureKind, CliAuthProviderSpec,
    CliAuthState,
};
pub use capabilities::{CliInvocationMode, CliProvider};
pub use jsonl_stream::CliStdoutStream;
pub use parsers::{parse_cli_line, CliParseState, CliToolLifecycleEvent, CliToolLifecyclePhase};
pub use runtime_flags::{
    append_cli_runtime_flags, normalize_claude_permission_mode, normalize_codex_sandbox,
    ReasoningEffort, ReasoningSummary,
};
pub use subprocess::{cli_env_from_params, resolve_binary, spawn_cli_process, CliSpawnConfig};
