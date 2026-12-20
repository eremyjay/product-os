//! Process-backed tool handler (JSON lines over stdin/stdout).

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::time::timeout;

use crate::protocol::tools::ToolCallResult;
use crate::registry::{McpRequestContext, ToolHandler};
use crate::response::McpResponseBuilder;
use crate::Result;

const DEFAULT_TIMEOUT_SECS: u64 = 30;

/// JSON request sent to process handlers (one line).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessHandlerRequest {
    pub tool: String,
    pub arguments: Map<String, Value>,
    pub context: ProcessHandlerContext,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessHandlerContext {
    pub protocol_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<String>,
}

/// Process handler wrapping a spawned command.
pub struct ProcessToolHandler {
    tool_name: String,
    command: String,
    args: Vec<String>,
    cwd: Option<PathBuf>,
    env: HashMap<String, String>,
    timeout: Duration,
    manifest_dir: PathBuf,
}

impl ProcessToolHandler {
    pub fn new(
        tool_name: impl Into<String>,
        command: impl Into<String>,
        args: Vec<String>,
        cwd: Option<PathBuf>,
        env: HashMap<String, String>,
        timeout_secs: Option<u64>,
        manifest_dir: PathBuf,
    ) -> Self {
        Self {
            tool_name: tool_name.into(),
            command: command.into(),
            args,
            cwd,
            env,
            timeout: Duration::from_secs(timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS)),
            manifest_dir,
        }
    }
}

#[async_trait]
impl ToolHandler for ProcessToolHandler {
    async fn call(
        &self,
        args: Map<String, Value>,
        ctx: &McpRequestContext,
    ) -> Result<ToolCallResult> {
        let req = ProcessHandlerRequest {
            tool: self.tool_name.clone(),
            arguments: args,
            context: ProcessHandlerContext {
                protocol_version: ctx.protocol_version.clone(),
                client_name: ctx.client_name.clone(),
                scopes: ctx.scopes.clone(),
            },
        };
        let line = serde_json::to_string(&req).map_err(crate::error::ProductOSMcpError::Json)?;

        let command = self.command.clone();
        let args = self.args.clone();
        let cwd = self
            .cwd
            .clone()
            .unwrap_or_else(|| self.manifest_dir.clone());
        let env = self.env.clone();
        let timeout_dur = self.timeout;

        let result =
            timeout(timeout_dur, async move {
                let mut child = Command::new(&command);
                child.args(&args);
                child.current_dir(&cwd);
                child.envs(&env);
                child.stdin(Stdio::piped());
                child.stdout(Stdio::piped());
                child.stderr(Stdio::piped());

                let mut child = child
                    .spawn()
                    .map_err(|e| crate::error::ProductOSMcpError::Other(format!("spawn: {e}")))?;

                if let Some(stdin) = child.stdin.as_mut() {
                    stdin.write_all(line.as_bytes()).await.map_err(|e| {
                        crate::error::ProductOSMcpError::Other(format!("stdin: {e}"))
                    })?;
                    stdin.write_all(b"\n").await.map_err(|e| {
                        crate::error::ProductOSMcpError::Other(format!("stdin: {e}"))
                    })?;
                }

                let stdout = child.stdout.take().ok_or_else(|| {
                    crate::error::ProductOSMcpError::Other("child stdout missing".into())
                })?;
                let mut reader = BufReader::new(stdout);
                let mut response_line = String::new();
                reader
                    .read_line(&mut response_line)
                    .await
                    .map_err(|e| crate::error::ProductOSMcpError::Other(format!("stdout: {e}")))?;

                let _ = child.kill().await;

                Ok::<String, crate::error::ProductOSMcpError>(response_line)
            })
            .await;

        match result {
            Err(_) => Ok(McpResponseBuilder::error(format!(
                "process handler timed out after {}s",
                self.timeout.as_secs()
            ))),
            Ok(Err(e)) => Ok(McpResponseBuilder::error(e.to_string())),
            Ok(Ok(line)) => parse_process_response(&line),
        }
    }
}

fn parse_process_response(line: &str) -> Result<ToolCallResult> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Ok(McpResponseBuilder::error(
            "process handler returned empty response",
        ));
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Raw {
        #[serde(default)]
        content: Vec<crate::protocol::content::ContentBlock>,
        #[serde(default)]
        is_error: bool,
        structured_content: Option<Value>,
        #[serde(default, rename = "_meta")]
        meta: Option<serde_json::Map<String, Value>>,
    }
    match serde_json::from_str::<Raw>(trimmed) {
        Ok(raw) => {
            if raw.content.is_empty() && !raw.is_error {
                Ok(McpResponseBuilder::success_json(&json!({})))
            } else if raw.content.is_empty() {
                Ok(McpResponseBuilder::error("process handler error"))
            } else {
                Ok(ToolCallResult {
                    content: raw.content,
                    is_error: raw.is_error,
                    structured_content: raw.structured_content,
                    meta: raw.meta,
                })
            }
        }
        Err(e) => Ok(McpResponseBuilder::error(format!(
            "invalid process handler JSON: {e}"
        ))),
    }
}
