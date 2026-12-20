#![allow(missing_docs)] // Internal/serde types; see crate docs or API.md.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc;

use super::CliProvider;
use crate::llm::parameters::Parameters;

/// Resolved spawn configuration for a CLI backend invocation.
#[derive(Debug, Clone)]
pub struct CliSpawnConfig {
    pub binary: PathBuf,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(String, String)>,
    pub stdin_payload: Option<String>,
    pub provider: CliProvider,
    /// Wall-clock limit for the subprocess (0 = no limit).
    pub timeout_secs: u64,
}

/// Resolve CLI binary: explicit override, default name, then fallbacks.
pub fn resolve_binary(
    provider: CliProvider,
    override_path: Option<&Path>,
) -> Result<PathBuf, String> {
    if let Some(path) = override_path {
        if path.exists() {
            return Ok(path.to_path_buf());
        }
        return Err(format!("cli_binary not found: {}", path.display()));
    }

    let names = std::iter::once(provider.default_binary_name())
        .chain(provider.binary_fallbacks().iter().copied());

    for name in names {
        if let Some(path) = which::which(name).ok() {
            return Ok(path);
        }
    }

    Err(format!(
        "{} CLI not found on PATH (tried `{}`{}). Install the CLI or set cli_binary.",
        match provider {
            CliProvider::Codex => "Codex",
            CliProvider::Claude => "Claude",
            CliProvider::Cursor => "Cursor",
        },
        provider.default_binary_name(),
        provider
            .binary_fallbacks()
            .iter()
            .map(|f| format!(", `{f}`"))
            .collect::<String>()
    ))
}

/// Build environment map from parameters (cli_env + passthrough).
pub fn cli_env_from_params(params: &Parameters) -> Vec<(String, String)> {
    params
        .cli_env
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// Spawn a CLI process and return a line receiver for stdout JSONL plus a shared stderr buffer.
pub async fn spawn_cli_process(
    config: CliSpawnConfig,
) -> Result<
    (
        mpsc::Receiver<std::io::Result<String>>,
        tokio::process::Child,
        Arc<Mutex<String>>,
    ),
    String,
> {
    let mut cmd = Command::new(&config.binary);
    let stdin_mode = if config.stdin_payload.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    // A cancelled launch or failed pipe setup must not leave the child running.
    cmd.kill_on_drop(true)
        .args(&config.args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(stdin_mode);

    if let Some(cwd) = &config.cwd {
        cmd.current_dir(cwd);
    }
    for (k, v) in &config.env {
        cmd.env(k, v);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn {}: {e}", config.binary.display()))?;

    let stderr_buf = Arc::new(Mutex::new(String::new()));
    if let Some(stderr) = child.stderr.take() {
        let stderr_accum = Arc::clone(&stderr_buf);
        tokio::spawn(async move {
            let mut reader = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = reader.next_line().await {
                let trimmed = line.trim_end();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(mut buf) = stderr_accum.lock() {
                    if !buf.is_empty() {
                        buf.push('\n');
                    }
                    buf.push_str(trimmed);
                }
            }
        });
    }

    if let Some(payload) = config.stdin_payload {
        use tokio::io::AsyncWriteExt;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(payload.as_bytes())
                .await
                .map_err(|e| format!("failed to write CLI stdin: {e}"))?;
            stdin
                .shutdown()
                .await
                .map_err(|e| format!("failed to close CLI stdin: {e}"))?;
        }
    }

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "CLI child stdout unavailable".to_string())?;

    let (tx, rx) = mpsc::channel::<std::io::Result<String>>(256);
    tokio::spawn(async move {
        let mut reader = BufReader::new(stdout).lines();
        loop {
            match reader.next_line().await {
                Ok(Some(line)) if line.trim().is_empty() => continue,
                Ok(Some(line)) => {
                    if tx.send(Ok(line)).await.is_err() {
                        return;
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    let _ = tx.send(Err(error)).await;
                    return;
                }
            }
        }
        let _ = tx
            .send(Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "CLI stdout closed",
            )))
            .await;
    });

    Ok((rx, child, stderr_buf))
}

// Lightweight PATH lookup without adding a dependency — use std::process::Command which.
mod which {
    use std::path::PathBuf;
    use std::process::Command;

    pub fn which(name: &str) -> Result<PathBuf, ()> {
        let path_var = std::env::var_os("PATH").unwrap_or_default();
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
        // Fallback: let the shell resolve via `command -v`
        if let Ok(output) = Command::new("sh")
            .arg("-c")
            .arg(format!("command -v {name}"))
            .output()
        {
            if output.status.success() {
                let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !path.is_empty() {
                    return Ok(PathBuf::from(path));
                }
            }
        }
        Err(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stdout_read_errors_are_forwarded_to_the_stream() {
        let config = CliSpawnConfig {
            binary: "/bin/sh".into(),
            args: vec!["-c".into(), "printf '\\377\\n'".into()],
            cwd: None,
            env: Vec::new(),
            stdin_payload: None,
            provider: CliProvider::Codex,
            timeout_secs: 0,
        };
        let (mut receiver, mut child, _) = spawn_cli_process(config).await.unwrap();
        let error = receiver.recv().await.unwrap().unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        let _ = child.wait().await;
    }
}
