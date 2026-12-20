//! CLI provider authentication: status probes, stderr classification, and login helpers.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::CliProvider;

/// Whether a CLI backend appears authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliAuthState {
    /// Could not determine (e.g. Cursor without API key).
    Unknown,
    /// Credentials present and valid.
    Authenticated,
    /// Not logged in.
    Unauthenticated,
    /// Session expired or revoked.
    Expired,
}

/// Kind of authentication failure inferred from CLI stderr.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliAuthFailureKind {
    /// Not logged in.
    Unauthenticated,
    /// API key missing or rejected.
    InvalidApiKey,
    /// Session expired or revoked.
    Expired,
}

/// Static metadata for a CLI provider's auth commands and env vars.
#[derive(Debug, Clone, Copy)]
pub struct CliAuthProviderSpec {
    /// CLI provider this spec describes.
    pub provider: CliProvider,
    /// Args after binary for `status` probe (empty = no dedicated status command).
    pub status_cmd: &'static [&'static str],
    /// Args after binary for interactive login.
    pub login_cmd: &'static [&'static str],
    /// Environment variable for headless API key auth.
    pub api_key_env: &'static str,
    /// Substrings in stderr that indicate auth failure.
    pub stderr_patterns: &'static [&'static str],
    /// Human-readable operator hint.
    pub auth_hint: &'static str,
}

impl CliProvider {
    /// Auth metadata for this provider.
    pub fn auth_spec(self) -> &'static CliAuthProviderSpec {
        match self {
            CliProvider::Codex => &CODEX_AUTH_SPEC,
            CliProvider::Claude => &CLAUDE_AUTH_SPEC,
            CliProvider::Cursor => &CURSOR_AUTH_SPEC,
        }
    }
}

const CODEX_AUTH_SPEC: CliAuthProviderSpec = CliAuthProviderSpec {
    provider: CliProvider::Codex,
    status_cmd: &["login", "status"],
    login_cmd: &["login"],
    api_key_env: "CODEX_API_KEY",
    stderr_patterns: &[
        "not logged in",
        "authentication required",
        "login required",
        "unauthorized",
        "invalid api key",
        "invalid_api_key",
    ],
    auth_hint: "Run `codex login` or set CODEX_API_KEY",
};

const CLAUDE_AUTH_SPEC: CliAuthProviderSpec = CliAuthProviderSpec {
    provider: CliProvider::Claude,
    status_cmd: &["auth", "status"],
    login_cmd: &["auth", "login"],
    api_key_env: "ANTHROPIC_API_KEY",
    stderr_patterns: &[
        "not logged in",
        "authentication required",
        "login required",
        "unauthorized",
        "invalid api key",
    ],
    auth_hint: "Run `claude auth login` or set ANTHROPIC_API_KEY",
};

const CURSOR_AUTH_SPEC: CliAuthProviderSpec = CliAuthProviderSpec {
    provider: CliProvider::Cursor,
    status_cmd: &[],
    login_cmd: &["login"],
    api_key_env: "CURSOR_API_KEY",
    stderr_patterns: &[
        "authentication required",
        "agent login",
        "not logged in",
        "login required",
        "unauthorized",
    ],
    auth_hint: "Run `cursor-agent login` or set CURSOR_API_KEY",
};

/// Classify stderr from a CLI subprocess as an auth failure.
pub fn classify_cli_auth_failure(
    provider: CliProvider,
    stderr: &str,
) -> Option<CliAuthFailureKind> {
    let lower = stderr.to_ascii_lowercase();
    if lower.contains("invalid api key") || lower.contains("invalid_api_key") {
        return Some(CliAuthFailureKind::InvalidApiKey);
    }
    if lower.contains("expired") && (lower.contains("token") || lower.contains("session")) {
        return Some(CliAuthFailureKind::Expired);
    }
    let spec = provider.auth_spec();
    for pat in spec.stderr_patterns {
        if lower.contains(pat) {
            return Some(CliAuthFailureKind::Unauthenticated);
        }
    }
    None
}

/// Classify a model error message that may wrap CLI stderr (`codex CLI: …`).
pub fn classify_cli_auth_failure_message(
    provider: CliProvider,
    message: &str,
) -> Option<CliAuthFailureKind> {
    classify_cli_auth_failure(provider, message)
}

/// Read API key from environment (host env or explicit map).
pub fn api_key_from_env(spec: &CliAuthProviderSpec, extra: &[(String, String)]) -> Option<String> {
    if let Ok(v) = std::env::var(spec.api_key_env) {
        let t = v.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    for (k, v) in extra {
        if k == spec.api_key_env {
            let t = v.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    None
}

/// Resolve CLI binary path (override or PATH lookup).
pub fn resolve_cli_binary(
    provider: CliProvider,
    override_path: Option<&Path>,
) -> Result<PathBuf, String> {
    super::resolve_binary(provider, override_path)
}

/// Probe authentication state for a CLI binary.
pub fn check_cli_auth_status(
    provider: CliProvider,
    binary: &Path,
    extra_env: &[(String, String)],
) -> CliAuthState {
    let spec = provider.auth_spec();
    if api_key_from_env(spec, extra_env).is_some() {
        return CliAuthState::Authenticated;
    }

    if spec.status_cmd.is_empty() {
        return CliAuthState::Unknown;
    }

    let mut cmd = Command::new(binary);
    cmd.args(spec.status_cmd);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let output = match cmd.output() {
        Ok(o) => o,
        Err(_) => return CliAuthState::Unknown,
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined = format!("{stdout}{stderr}").to_ascii_lowercase();

    if !output.status.success() {
        if combined.contains("not logged") || combined.contains("logged out") {
            return CliAuthState::Unauthenticated;
        }
        return CliAuthState::Unknown;
    }

    match provider {
        CliProvider::Claude => parse_claude_auth_status(&stdout),
        CliProvider::Codex => {
            if combined.contains("logged in") {
                CliAuthState::Authenticated
            } else {
                CliAuthState::Unauthenticated
            }
        }
        CliProvider::Cursor => CliAuthState::Unknown,
    }
}

fn parse_claude_auth_status(stdout: &str) -> CliAuthState {
    let trimmed = stdout.trim();
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if v.get("loggedIn").and_then(|b| b.as_bool()) == Some(true) {
            return CliAuthState::Authenticated;
        }
        if v.get("loggedIn").and_then(|b| b.as_bool()) == Some(false) {
            return CliAuthState::Unauthenticated;
        }
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("logged in") || lower.contains("\"loggedin\":true") {
        CliAuthState::Authenticated
    } else if lower.contains("not logged") {
        CliAuthState::Unauthenticated
    } else {
        CliAuthState::Unknown
    }
}

/// Attempt headless login with an API key (Codex pipes to stdin; others rely on env).
pub fn try_api_key_login(
    provider: CliProvider,
    binary: &Path,
    api_key: &str,
) -> Result<(), String> {
    match provider {
        CliProvider::Codex => {
            let mut child = Command::new(binary)
                .args(["login", "--with-api-key"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|e| format!("spawn codex login --with-api-key: {e}"))?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin
                    .write_all(api_key.as_bytes())
                    .map_err(|e| format!("write api key to codex login: {e}"))?;
            }
            let output = child
                .wait_with_output()
                .map_err(|e| format!("wait codex login: {e}"))?;
            if output.status.success() {
                Ok(())
            } else {
                let err = String::from_utf8_lossy(&output.stderr);
                Err(format!("codex login --with-api-key failed: {}", err.trim()))
            }
        }
        CliProvider::Claude | CliProvider::Cursor => {
            // Claude/Cursor read API keys from env on inference; no separate login step required.
            let _ = (binary, api_key);
            Ok(())
        }
    }
}

/// Spawn interactive vendor login (inherits stdio). Caller must `wait()` on the child.
pub fn spawn_interactive_cli_login(
    provider: CliProvider,
    binary: &Path,
) -> Result<std::process::Child, String> {
    let spec = provider.auth_spec();
    Command::new(binary)
        .args(spec.login_cmd)
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("spawn {} login: {e}", binary.display()))
}

/// Poll until authenticated or timeout (sync; for TTY recovery).
pub fn poll_cli_auth_until(
    provider: CliProvider,
    binary: &Path,
    extra_env: &[(String, String)],
    timeout_secs: u64,
    interval_secs: u64,
) -> CliAuthState {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs.max(1));
    let interval = std::time::Duration::from_secs(interval_secs.max(1));
    loop {
        let state = check_cli_auth_status(provider, binary, extra_env);
        if state == CliAuthState::Authenticated {
            return state;
        }
        if std::time::Instant::now() >= deadline {
            return check_cli_auth_status(provider, binary, extra_env);
        }
        std::thread::sleep(interval);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_codex_auth_stderr() {
        assert_eq!(
            classify_cli_auth_failure(CliProvider::Codex, "Error: not logged in"),
            Some(CliAuthFailureKind::Unauthenticated)
        );
    }

    #[test]
    fn classify_claude_not_logged_in() {
        assert_eq!(
            classify_cli_auth_failure(CliProvider::Claude, "Not logged in"),
            Some(CliAuthFailureKind::Unauthenticated)
        );
    }

    #[test]
    fn classify_cursor_auth_required() {
        assert_eq!(
            classify_cli_auth_failure(CliProvider::Cursor, "Authentication required"),
            Some(CliAuthFailureKind::Unauthenticated)
        );
        assert_eq!(
            classify_cli_auth_failure(CliProvider::Cursor, "Please run agent login"),
            Some(CliAuthFailureKind::Unauthenticated)
        );
    }

    #[test]
    fn classify_invalid_api_key() {
        assert_eq!(
            classify_cli_auth_failure(CliProvider::Codex, "Invalid API key provided"),
            Some(CliAuthFailureKind::InvalidApiKey)
        );
    }

    #[test]
    fn parse_claude_json_status() {
        assert_eq!(
            parse_claude_auth_status(r#"{"loggedIn":true}"#),
            CliAuthState::Authenticated
        );
        assert_eq!(
            parse_claude_auth_status(r#"{"loggedIn":false}"#),
            CliAuthState::Unauthenticated
        );
    }

    #[test]
    fn api_key_from_env_reads_host() {
        let spec = CliProvider::Codex.auth_spec();
        std::env::set_var("CODEX_API_KEY", "test-key-123");
        let key = api_key_from_env(spec, &[]);
        std::env::remove_var("CODEX_API_KEY");
        assert_eq!(key.as_deref(), Some("test-key-123"));
    }
}
