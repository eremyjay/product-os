pub mod process;
pub mod restrictions;
pub mod sandbox_noop;

#[cfg(target_os = "linux")]
pub mod sandbox_linux;

#[cfg(target_os = "macos")]
pub mod sandbox_macos;

#[cfg(target_os = "windows")]
pub mod sandbox_windows;

use std::net::IpAddr;
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, atomic::AtomicBool};
use std::time::Duration;

use ipnet::IpNet;
use product_os_log_trace::LogTrace;
use url::Url;

use crate::acl::AclVerdict;
use crate::config::SandboxConfig;
use crate::error::{Result, SandboxError};
use crate::logging;
use crate::policy::{PolicyEngine, Verdict};
use crate::prompt::{CacheMode, Prompter};
use crate::state::{AuditCategory, AuditEntry, SandboxState};
use crate::workspace::session::SessionDir;

// ---------------------------------------------------------------------------
// OsSandbox trait
// ---------------------------------------------------------------------------

/// Extension point for OS-level sandbox restrictions.
///
/// Implementors can hook into three points of the spawn lifecycle:
///
/// 1. `wrap_command` -- rewrite the program/args before `Command::new` (e.g.
///    macOS `sandbox-exec` prefix).
/// 2. `apply` -- mutate the `Command` before spawn (e.g. Linux `pre_exec`).
/// 3. `post_spawn` -- act on the `Child` after spawn (e.g. Windows Job Object
///    assignment).
pub trait OsSandbox: Send + Sync {
    fn apply(&self, command: &mut Command) -> std::result::Result<(), SandboxError>;
    fn name(&self) -> &str;

    /// If `Some`, the executor rewrites the command to run under a wrapper.
    /// Returns `(program, prefix_args)` that are prepended to the original
    /// command and arguments.
    fn wrap_command(&self) -> Option<(String, Vec<String>)> {
        None
    }

    /// Called immediately after the child process is spawned, before waiting.
    /// Used on platforms where restrictions are applied post-spawn (e.g. Windows
    /// Job Object assignment).
    fn post_spawn(&self, _child: &std::process::Child) -> std::result::Result<(), SandboxError> {
        Ok(())
    }

    #[cfg(windows)]
    fn post_spawn_pty_handle(
        &self,
        _handle: std::os::windows::io::RawHandle,
    ) -> std::result::Result<(), SandboxError> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// ExecutionResult
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ExecutionResult {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub duration: Duration,
    pub command: String,
    pub args: Vec<String>,
    pub sandbox_type: String,
}

// ---------------------------------------------------------------------------
// Sandbox — the main public type
// ---------------------------------------------------------------------------

pub struct Sandbox {
    config: SandboxConfig,
    policy_engine: PolicyEngine,
    prompter: Prompter,
    os_sandbox: Box<dyn OsSandbox>,
    state: SandboxState,
    session_dir: Option<SessionDir>,
    env_filter: Option<std::collections::HashMap<String, String>>,
    dry_run_mode: bool,
    cancellation: Option<Arc<AtomicBool>>,
    log_trace: LogTrace,
}

impl Sandbox {
    pub fn new(config: SandboxConfig) -> Result<Self> {
        Self::new_with_log_trace(config, LogTrace::noop())
    }

    /// Creates a sandbox using the host's event policy for runtime diagnostics.
    pub fn new_with_log_trace(config: SandboxConfig, log_trace: LogTrace) -> Result<Self> {
        for warning in config.permission_conflict_warnings() {
            logging::emit_conflict(&log_trace, &warning);
        }

        let policy_config = config.policy.clone().unwrap_or_default();
        let policy_engine = PolicyEngine::from_config(&policy_config)?;
        let prompter = Prompter::new(CacheMode::CacheByFullCommand);
        let os_sandbox = create_os_sandbox_with_log_trace(&config, &log_trace)?;
        let state = SandboxState::new();

        let session_dir = if let Some(ref session_cfg) =
            config.sandbox.as_ref().and_then(|s| s.session_dir.clone())
        {
            Some(SessionDir::new(session_cfg)?)
        } else {
            None
        };

        let env_filter = config.environment.as_ref().map(process::build_env_filter);

        Ok(Sandbox {
            config,
            policy_engine,
            prompter,
            os_sandbox,
            state,
            session_dir,
            env_filter,
            dry_run_mode: false,
            cancellation: None,
            log_trace,
        })
    }

    /// Create a sandbox with a custom [`Prompter`] for permission prompts.
    ///
    /// This allows callers to inject their own [`PromptBackend`] implementation
    /// (e.g. a CLI-interactive backend or an auto-deny backend for daemon mode).
    pub fn new_with_prompter(config: SandboxConfig, prompter: Prompter) -> Result<Self> {
        Self::new_with_prompter_and_log_trace(config, prompter, LogTrace::noop())
    }

    /// Creates a sandbox with a custom prompter and the host's event policy.
    pub fn new_with_prompter_and_log_trace(
        config: SandboxConfig,
        prompter: Prompter,
        log_trace: LogTrace,
    ) -> Result<Self> {
        for warning in config.permission_conflict_warnings() {
            logging::emit_conflict(&log_trace, &warning);
        }

        let policy_config = config.policy.clone().unwrap_or_default();
        let policy_engine = PolicyEngine::from_config(&policy_config)?;
        let os_sandbox = create_os_sandbox_with_log_trace(&config, &log_trace)?;
        let state = SandboxState::new();

        let session_dir = if let Some(ref session_cfg) =
            config.sandbox.as_ref().and_then(|s| s.session_dir.clone())
        {
            Some(SessionDir::new(session_cfg)?)
        } else {
            None
        };

        let env_filter = config.environment.as_ref().map(process::build_env_filter);

        Ok(Sandbox {
            config,
            policy_engine,
            prompter,
            os_sandbox,
            state,
            session_dir,
            env_filter,
            dry_run_mode: false,
            cancellation: None,
            log_trace,
        })
    }

    pub fn builder() -> crate::config::builder::SandboxConfigBuilder {
        crate::config::builder::SandboxConfigBuilder::new()
    }

    pub fn state(&self) -> &SandboxState {
        &self.state
    }

    /// Attach a host cancellation flag that terminates any currently running child process.
    pub fn set_cancellation_flag(&mut self, cancellation: Arc<AtomicBool>) {
        self.cancellation = Some(cancellation);
    }

    pub fn session_path(&self) -> Option<&Path> {
        self.session_dir.as_ref().map(|s| s.path())
    }

    pub fn session_write_file(&self, name: &str, contents: &str) -> Result<std::path::PathBuf> {
        self.session_dir
            .as_ref()
            .ok_or_else(|| SandboxError::SessionDir("no session directory configured".into()))?
            .write_file(name, contents)
    }

    pub fn session_read_file(&self, name: &str) -> Result<String> {
        self.session_dir
            .as_ref()
            .ok_or_else(|| SandboxError::SessionDir("no session directory configured".into()))?
            .read_file(name)
    }

    pub fn session_list_files(&self) -> Result<Vec<String>> {
        self.session_dir
            .as_ref()
            .ok_or_else(|| SandboxError::SessionDir("no session directory configured".into()))?
            .list_files()
    }

    pub fn persist_session(&mut self) -> Result<std::path::PathBuf> {
        self.session_dir
            .as_mut()
            .ok_or_else(|| SandboxError::SessionDir("no session directory configured".into()))
            .map(|s| s.persist())
    }

    pub fn set_dry_run(&mut self, enabled: bool) {
        self.dry_run_mode = enabled;
    }

    pub fn execute(&mut self, command: &str, args: &[&str]) -> Result<ExecutionResult> {
        self.check_policy(command, args)?;

        if self.dry_run_mode {
            return Ok(ExecutionResult {
                exit_code: 0,
                stdout: String::new(),
                stderr: String::new(),
                duration: Duration::ZERO,
                command: command.to_string(),
                args: args.iter().map(|s| s.to_string()).collect(),
                sandbox_type: format!("dry-run ({})", self.os_sandbox.name()),
            });
        }

        let result = self.run_command(command, args, None, None)?;
        Ok(self.record_command_success(command, result, None))
    }

    /// Execute a command with the working directory set to a [`Workspace`] path.
    pub fn execute_in_workspace(
        &mut self,
        command: &str,
        args: &[&str],
        workspace: &crate::workspace::Workspace,
    ) -> Result<ExecutionResult> {
        self.check_policy(command, args)?;
        let result = self.run_command(command, args, Some(workspace.path()), None)?;
        Ok(self.record_command_success(command, result, None))
    }

    /// Execute a command with an explicit working directory.
    pub fn execute_in_dir(
        &mut self,
        command: &str,
        args: &[&str],
        working_dir: &Path,
    ) -> Result<ExecutionResult> {
        self.check_policy(command, args)?;
        let result = self.run_command(command, args, Some(working_dir), None)?;
        Ok(self.record_command_success(command, result, None))
    }

    /// Run `command` in `working_dir`, writing `stdin_body` to the child stdin (UTF-8 JSON for agent tools).
    pub fn execute_in_dir_with_stdin(
        &mut self,
        command: &str,
        args: &[&str],
        working_dir: &Path,
        stdin_body: &[u8],
    ) -> Result<ExecutionResult> {
        self.execute_in_dir_with_stdin_env(command, args, working_dir, stdin_body, &[])
    }

    /// Like [`Self::execute_in_dir_with_stdin`], with extra environment variables for the child process.
    pub fn execute_in_dir_with_stdin_env(
        &mut self,
        command: &str,
        args: &[&str],
        working_dir: &Path,
        stdin_body: &[u8],
        env_overrides: &[(String, String)],
    ) -> Result<ExecutionResult> {
        self.check_policy(command, args)?;

        if self.dry_run_mode {
            return Ok(ExecutionResult {
                exit_code: 0,
                stdout: String::new(),
                stderr: String::new(),
                duration: Duration::ZERO,
                command: command.to_string(),
                args: args.iter().map(|s| s.to_string()).collect(),
                sandbox_type: format!("dry-run ({})", self.os_sandbox.name()),
            });
        }

        let result = self.run_command_with_stdin(
            command,
            args,
            Some(working_dir),
            if env_overrides.is_empty() {
                None
            } else {
                Some(env_overrides)
            },
            stdin_body,
        )?;
        Ok(self.record_command_success(command, result, None))
    }

    pub fn execute_with_env(
        &mut self,
        command: &str,
        args: &[&str],
        env_overrides: &[(String, String)],
    ) -> Result<ExecutionResult> {
        self.check_policy(command, args)?;
        let result = self.run_command(command, args, None, Some(env_overrides))?;
        Ok(self.record_command_success(command, result, None))
    }

    pub fn execute_in_dir_with_env(
        &mut self,
        command: &str,
        args: &[&str],
        working_dir: &Path,
        env_overrides: &[(String, String)],
    ) -> Result<ExecutionResult> {
        self.check_policy(command, args)?;
        let result = self.run_command(command, args, Some(working_dir), Some(env_overrides))?;
        Ok(self.record_command_success(command, result, None))
    }

    pub fn execute_in_dir_with_timeout(
        &mut self,
        command: &str,
        args: &[&str],
        working_dir: &Path,
        timeout: Duration,
    ) -> Result<ExecutionResult> {
        self.check_policy(command, args)?;
        let log_trace = self.log_trace.clone();
        crate::process_diagnostics::observe_with_output(
            &log_trace,
            "wall_timeout",
            |stage, counts| {
                *stage = "spawn";
                let child = process::spawn_command_observed(
                    command,
                    args,
                    Some(working_dir),
                    self.env_filter.as_ref(),
                    None,
                    &*self.os_sandbox,
                    None,
                    stage,
                    counts,
                )?;

                *stage = "wait_output";
                let mut result = process::execute_with_timeout_observed(
                    child,
                    Some(timeout),
                    self.cancellation.clone(),
                    Arc::clone(counts),
                )?;
                result.command = command.to_string();
                result.args = args.iter().map(|s| s.to_string()).collect();
                result.sandbox_type = self.os_sandbox.name().to_string();
                Ok(self.record_command_success(command, result, Some("wall timeout")))
            },
        )
    }

    /// Execute a command with the working directory set to the session directory.
    pub fn execute_in_session(&mut self, command: &str, args: &[&str]) -> Result<ExecutionResult> {
        self.check_policy(command, args)?;
        let session_path = self
            .session_dir
            .as_ref()
            .ok_or_else(|| SandboxError::SessionDir("no session directory configured".into()))?
            .path()
            .to_path_buf();
        let result = self.run_command(command, args, Some(&session_path), None)?;
        Ok(self.record_command_success(command, result, None))
    }

    pub fn execute_in_pty(
        &mut self,
        command: &str,
        args: &[&str],
        working_dir: Option<&Path>,
        env_overrides: &[(String, String)],
        timeout: Duration,
        check_interval: Option<Duration>,
    ) -> Result<ExecutionResult> {
        self.check_policy(command, args)?;
        let log_trace = self.log_trace.clone();
        crate::process_diagnostics::observe_with_output(&log_trace, "pty", |stage, counts| {
            let prepared = process::prepare_command(
                command,
                args,
                working_dir,
                self.env_filter.as_ref(),
                Some(env_overrides),
                &*self.os_sandbox,
            );
            *stage = "pty_run";
            let mut result = process::execute_in_pty_observed(
                &prepared,
                timeout,
                check_interval,
                &*self.os_sandbox,
                self.cancellation.as_deref(),
                stage,
                counts,
            )?;
            result.command = command.to_string();
            result.args = args.iter().map(|s| s.to_string()).collect();
            result.sandbox_type = format!("pty ({})", self.os_sandbox.name());
            Ok(self.record_command_success(command, result, Some("interactive pty")))
        })
    }

    pub fn execute_streaming(&mut self, command: &str, args: &[&str]) -> Result<ExecutionResult> {
        self.check_policy(command, args)?;
        let log_trace = self.log_trace.clone();
        crate::process_diagnostics::observe_with_output(&log_trace, "streaming", |stage, counts| {
            let env_filter = self.env_filter.as_ref();
            *stage = "spawn";
            let child = process::spawn_command_observed(
                command,
                args,
                None,
                env_filter,
                None,
                &*self.os_sandbox,
                None,
                stage,
                counts,
            )?;

            let sandbox_name = self.os_sandbox.name().to_string();
            *stage = "wait_output";
            let mut result = process::stream_output_observed(
                child,
                true,
                true,
                self.cancellation.clone(),
                Arc::clone(counts),
            )?;
            result.command = command.to_string();
            result.args = args.iter().map(|s| s.to_string()).collect();
            result.sandbox_type = sandbox_name;

            logging::emit_execution(
                &self.log_trace,
                result.exit_code == 0,
                result.duration.as_millis() as u64,
            );

            Ok(self.record_command_success(command, result, Some("streaming")))
        })
    }

    /// Evaluate all ACLs without executing the command, reporting verdicts.
    pub fn dry_run(&self, command: &str, args: &[&str]) -> DryRunResult {
        let command_verdict = {
            let verdict = self.policy_engine.evaluate(command, args);
            match verdict {
                Verdict::Allow => AclVerdict::Allow {
                    matched_rule: "policy:allow".into(),
                },
                Verdict::Deny => AclVerdict::Deny {
                    matched_rule: "policy:deny".into(),
                },
                Verdict::Prompt(msg) => AclVerdict::Deny {
                    matched_rule: format!("policy:prompt({})", msg),
                },
            }
        };

        let mut warnings = Vec::new();

        let resolved_paths = process::resolve_command_path(command);
        if resolved_paths.len() > 1 {
            warnings.push(format!(
                "command '{}' resolves to '{}'",
                command, resolved_paths[1]
            ));
        }

        DryRunResult {
            command_verdict,
            filesystem_verdicts: Vec::new(),
            network_verdicts: Vec::new(),
            environment_verdicts: Vec::new(),
            signal_verdicts: Vec::new(),
            warnings,
        }
    }

    pub fn check_file_read(&mut self, path: &Path) -> Result<()> {
        self.check_file_access(path, AuditCategory::FileRead)
    }

    pub fn check_file_write(&mut self, path: &Path) -> Result<()> {
        self.check_file_access(path, AuditCategory::FileWrite)
    }

    pub fn check_network_connect(&mut self, target: &str) -> Result<()> {
        let restrictions = restrictions::ResolvedRestrictions::from_config(&self.config);
        let perms = &restrictions.permissions;

        if !perms.network {
            return self.handle_acl_denied(
                AuditCategory::NetworkConnect,
                target,
                "network access is disabled by sandbox permissions",
                "permissions.network",
            );
        }

        let parsed = parse_network_target(target);
        let parsed_components = parsed.is_some();
        let host = parsed
            .as_ref()
            .and_then(|p| p.host.as_deref())
            .unwrap_or(target);
        let host_lc = host.to_ascii_lowercase();
        let allow_hosts = &restrictions.network.allow_hosts;
        let deny_hosts = &restrictions.network.deny_hosts;

        if deny_hosts
            .iter()
            .any(|rule| host_matches_rule(&host_lc, &rule.to_ascii_lowercase()))
        {
            return self.handle_acl_denied(
                AuditCategory::NetworkConnect,
                target,
                "target host is denied by sandbox policy",
                "network.hosts.deny",
            );
        }

        if !allow_hosts.is_empty()
            && !allow_hosts
                .iter()
                .any(|rule| host_matches_rule(&host_lc, &rule.to_ascii_lowercase()))
        {
            return self.handle_acl_denied(
                AuditCategory::NetworkConnect,
                target,
                "target host is not in the sandbox allowlist",
                "network.hosts.allow",
            );
        }

        if let Some(parsed) = parsed {
            if let Some(ip) = parsed.ip {
                if restrictions
                    .network
                    .deny_ip_addresses
                    .iter()
                    .any(|rule| ip_matches_rule(ip, rule))
                {
                    return self.handle_acl_denied(
                        AuditCategory::NetworkConnect,
                        target,
                        "target IP address is denied by sandbox policy",
                        "network.ip_addresses.deny",
                    );
                }

                if !restrictions.network.allow_ip_addresses.is_empty()
                    && !restrictions
                        .network
                        .allow_ip_addresses
                        .iter()
                        .any(|rule| ip_matches_rule(ip, rule))
                {
                    return self.handle_acl_denied(
                        AuditCategory::NetworkConnect,
                        target,
                        "target IP address is not in the sandbox allowlist",
                        "network.ip_addresses.allow",
                    );
                }
            }

            if let Some(port) = parsed.port {
                if restrictions
                    .network
                    .deny_tcp_ports
                    .iter()
                    .any(|range| range.contains(port))
                    && !matches!(parsed.transport, Some(NetworkTransport::Udp))
                {
                    return self.handle_acl_denied(
                        AuditCategory::NetworkConnect,
                        target,
                        "target TCP port is denied by sandbox policy",
                        "network.tcp_ports.deny",
                    );
                }

                if restrictions
                    .network
                    .deny_udp_ports
                    .iter()
                    .any(|range| range.contains(port))
                    && !matches!(parsed.transport, Some(NetworkTransport::Tcp))
                {
                    return self.handle_acl_denied(
                        AuditCategory::NetworkConnect,
                        target,
                        "target UDP port is denied by sandbox policy",
                        "network.udp_ports.deny",
                    );
                }
            }
        }

        crate::decision_diagnostics::emit(
            &self.log_trace,
            AuditCategory::NetworkConnect,
            "network",
            if parsed_components {
                "acl_allowed"
            } else {
                "network_unparsed_allowed"
            },
        );
        self.state.stats.network_connections += 1;
        self.log_audit(AuditCategory::NetworkConnect, target, "allow", None);
        Ok(())
    }

    fn run_command(
        &mut self,
        command: &str,
        args: &[&str],
        working_dir: Option<&Path>,
        env_overrides: Option<&[(String, String)]>,
    ) -> Result<ExecutionResult> {
        let log_trace = self.log_trace.clone();
        crate::process_diagnostics::observe_with_output(&log_trace, "buffered", |stage, counts| {
            let resources = self.config.resources.as_ref();
            let timeout = resources
                .and_then(|r| r.timeout_seconds)
                .map(Duration::from_secs);
            let idle_timeout = resources
                .and_then(|r| r.idle_timeout_seconds)
                .map(Duration::from_secs);

            let env_filter = self.env_filter.as_ref();
            *stage = "spawn";
            let child = process::spawn_command_observed(
                command,
                args,
                working_dir,
                env_filter,
                env_overrides,
                &*self.os_sandbox,
                None,
                stage,
                counts,
            )?;

            let sandbox_name = self.os_sandbox.name().to_string();
            *stage = "wait_output";
            let mut result = if let Some(idle) = idle_timeout {
                *stage = "idle_wait_output";
                process::execute_with_idle_timeout_observed(
                    child,
                    timeout,
                    idle,
                    self.cancellation.clone(),
                    Arc::clone(counts),
                )?
            } else {
                process::execute_with_timeout_observed(
                    child,
                    timeout,
                    self.cancellation.clone(),
                    Arc::clone(counts),
                )?
            };
            result.command = command.to_string();
            result.args = args.iter().map(|s| s.to_string()).collect();
            result.sandbox_type = sandbox_name;

            logging::emit_execution(
                &self.log_trace,
                result.exit_code == 0,
                result.duration.as_millis() as u64,
            );

            Ok(result)
        })
    }

    fn record_command_success(
        &mut self,
        command: &str,
        result: ExecutionResult,
        detail: Option<&str>,
    ) -> ExecutionResult {
        self.state.stats.commands_allowed += 1;
        self.log_audit(AuditCategory::Command, command, "allow", detail);
        result
    }

    fn run_command_with_stdin(
        &mut self,
        command: &str,
        args: &[&str],
        working_dir: Option<&Path>,
        env_overrides: Option<&[(String, String)]>,
        stdin_body: &[u8],
    ) -> Result<ExecutionResult> {
        let log_trace = self.log_trace.clone();
        crate::process_diagnostics::observe_with_output(&log_trace, "stdin", |stage, counts| {
            let resources = self.config.resources.as_ref();
            let timeout = resources
                .and_then(|r| r.timeout_seconds)
                .map(Duration::from_secs);
            let idle_timeout = resources
                .and_then(|r| r.idle_timeout_seconds)
                .map(Duration::from_secs);

            let env_filter = self.env_filter.as_ref();
            *stage = "spawn_and_stdin";
            let child = process::spawn_command_observed(
                command,
                args,
                working_dir,
                env_filter,
                env_overrides,
                &*self.os_sandbox,
                Some(stdin_body),
                stage,
                counts,
            )?;

            let sandbox_name = self.os_sandbox.name().to_string();
            *stage = "wait_output";
            let mut result = if let Some(idle) = idle_timeout {
                *stage = "idle_wait_output";
                process::execute_with_idle_timeout_observed(
                    child,
                    timeout,
                    idle,
                    self.cancellation.clone(),
                    Arc::clone(counts),
                )?
            } else {
                process::execute_with_timeout_observed(
                    child,
                    timeout,
                    self.cancellation.clone(),
                    Arc::clone(counts),
                )?
            };
            result.command = command.to_string();
            result.args = args.iter().map(|s| s.to_string()).collect();
            result.sandbox_type = sandbox_name;

            logging::emit_execution(
                &self.log_trace,
                result.exit_code == 0,
                result.duration.as_millis() as u64,
            );

            Ok(result)
        })
    }

    fn check_policy(&mut self, command: &str, args: &[&str]) -> Result<()> {
        let candidates = process::resolve_command_path(command);
        // Resolve aliases solely to give explicit deny rules precedence. The
        // primary policy evaluation stays on the caller-supplied command so a
        // normal `allow = ["echo"]` does not lose to the default deny verdict
        // for `/usr/bin/echo`.
        if candidates
            .iter()
            .skip(1)
            .any(|candidate| self.policy_engine.has_deny_match(candidate, args))
        {
            crate::decision_diagnostics::emit(
                &self.log_trace,
                AuditCategory::Command,
                "resolved_command",
                "resolved_rule_denied",
            );
            self.state.stats.commands_denied += 1;
            self.log_audit(
                AuditCategory::Command,
                command,
                "deny",
                Some("matched resolved command path"),
            );
            return Err(SandboxError::CommandDenied {
                command: command.to_string(),
                args: args.iter().map(|s| s.to_string()).collect(),
            });
        }
        let verdict = self.policy_engine.evaluate(command, args);
        match verdict {
            Verdict::Allow => {
                crate::decision_diagnostics::emit(
                    &self.log_trace,
                    AuditCategory::Command,
                    "command_rules",
                    "rule_allowed",
                );
                Ok(())
            }
            Verdict::Deny => {
                logging::emit_denied(&self.log_trace, false);
                self.state.stats.commands_denied += 1;
                self.log_audit(AuditCategory::Command, command, "deny", None);
                Err(SandboxError::CommandDenied {
                    command: command.to_string(),
                    args: args.iter().map(|s| s.to_string()).collect(),
                })
            }
            Verdict::Prompt(msg) => {
                let allowed = match self.prompter.prompt(command, args, &msg) {
                    Ok(value) => value,
                    Err(error) => {
                        crate::decision_diagnostics::emit(
                            &self.log_trace,
                            AuditCategory::Command,
                            "command_rules",
                            crate::decision_diagnostics::prompt_failure_reason(&error),
                        );
                        return Err(error);
                    }
                };
                if allowed {
                    crate::decision_diagnostics::emit(
                        &self.log_trace,
                        AuditCategory::Command,
                        "command_rules",
                        "prompt_allowed",
                    );
                    Ok(())
                } else {
                    logging::emit_denied(&self.log_trace, true);
                    self.state.stats.commands_denied += 1;
                    self.log_audit(
                        AuditCategory::Command,
                        command,
                        "deny",
                        Some("user denied prompt"),
                    );
                    Err(SandboxError::CommandDenied {
                        command: command.to_string(),
                        args: args.iter().map(|s| s.to_string()).collect(),
                    })
                }
            }
        }
    }

    fn log_audit(
        &mut self,
        category: AuditCategory,
        target: &str,
        verdict: &str,
        detail: Option<&str>,
    ) {
        let entry = AuditEntry {
            timestamp: chrono::Utc::now(),
            category,
            target: target.to_string(),
            verdict: verdict.to_string(),
            detail: detail.map(|s| s.to_string()),
            source_file: None,
        };

        let audit_config = self.config.sandbox.as_ref().and_then(|s| s.audit.as_ref());

        if let Some(cfg) = audit_config
            && let Err(err) = self.state.write_audit_entry_detailed(
                &entry,
                cfg.log_file.as_deref(),
                cfg.format.as_ref(),
            )
        {
            logging::emit_audit_failure(&self.log_trace, &err);
        }

        let max_entries = audit_config.and_then(|cfg| cfg.max_entries);
        self.state.log_entry_with_limit(entry, max_entries);
    }

    fn check_file_access(&mut self, path: &Path, category: AuditCategory) -> Result<()> {
        let restrictions = restrictions::ResolvedRestrictions::from_config(&self.config);
        let perms = &restrictions.permissions;
        let path_string = path.to_string_lossy().to_string();
        let targets = restrictions::resolve_path_targets(&path_string);

        let (perm_allowed, allow_paths, deny_paths, detail, stat_counter) = match category {
            AuditCategory::FileRead => (
                perms.file_read,
                &restrictions.filesystem.read_paths,
                &restrictions.filesystem.deny_read_paths,
                "file reads are disabled by sandbox permissions",
                "read",
            ),
            AuditCategory::FileWrite => (
                perms.file_write,
                &restrictions.filesystem.write_paths,
                &restrictions.filesystem.deny_write_paths,
                "file writes are disabled by sandbox permissions",
                "write",
            ),
            AuditCategory::FileExecute => (
                perms.process_spawn,
                &restrictions.filesystem.execute_paths,
                &restrictions.filesystem.deny_execute_paths,
                "file execution is disabled by sandbox permissions",
                "execute",
            ),
            _ => {
                return Err(SandboxError::Execution(format!(
                    "unsupported file access category: {:?}",
                    category
                )));
            }
        };

        if !perm_allowed {
            return self.handle_acl_denied(category, &path_string, detail, "permissions");
        }

        if targets
            .iter()
            .any(|target| path_matches_any(target, &restrictions.filesystem.deny_paths))
            || targets
                .iter()
                .any(|target| path_matches_any(target, deny_paths))
        {
            return self.handle_acl_denied(
                category,
                &path_string,
                "path is denied by sandbox filesystem policy",
                "filesystem.deny",
            );
        }

        if !allow_paths.is_empty()
            && !targets
                .iter()
                .any(|target| path_matches_any(target, allow_paths))
        {
            return self.handle_acl_denied(
                category,
                &path_string,
                "path is outside the sandbox allowlist",
                "filesystem.allow",
            );
        }

        match stat_counter {
            "read" => self.state.stats.files_read += 1,
            "write" => self.state.stats.files_written += 1,
            _ => {}
        }
        crate::decision_diagnostics::emit(&self.log_trace, category, "filesystem", "acl_allowed");
        self.log_audit(category, &path_string, "allow", None);
        Ok(())
    }

    fn handle_acl_denied(
        &mut self,
        category: AuditCategory,
        target: &str,
        detail: &str,
        rule_source: &str,
    ) -> Result<()> {
        let should_prompt = matches!(
            self.config.sandbox.as_ref().and_then(|s| s.on_deny),
            Some(crate::config::DenyAction::Prompt)
        );

        if should_prompt {
            let response = match self.prompter.prompt_access(&crate::prompt::PromptContext {
                category,
                target: target.to_string(),
                message: detail.to_string(),
                rule_source: rule_source.to_string(),
            }) {
                Ok(value) => value,
                Err(error) => {
                    crate::decision_diagnostics::emit(
                        &self.log_trace,
                        category,
                        rule_source,
                        crate::decision_diagnostics::prompt_failure_reason(&error),
                    );
                    return Err(error);
                }
            };
            if !matches!(response, crate::prompt::PromptResponse::Deny) {
                crate::decision_diagnostics::emit(
                    &self.log_trace,
                    category,
                    rule_source,
                    "acl_prompt_allowed",
                );
                self.log_audit(category, target, "allow", Some("user approved prompt"));
                return Ok(());
            }
        }

        crate::decision_diagnostics::emit(
            &self.log_trace,
            category,
            rule_source,
            if should_prompt {
                "acl_prompt_denied"
            } else {
                "acl_denied"
            },
        );
        if category == AuditCategory::NetworkConnect {
            self.state.stats.network_denied += 1
        }
        self.log_audit(category, target, "deny", Some(detail));
        Err(SandboxError::AclDenied {
            category: format!("{:?}", category),
            target: target.to_string(),
            detail: detail.to_string(),
        })
    }
}

fn path_matches_any(target: &str, rules: &[String]) -> bool {
    rules.iter().any(|rule| path_matches_rule(target, rule))
}

fn path_matches_rule(target: &str, rule: &str) -> bool {
    if target == rule {
        return true;
    }
    let normalized_rule = rule.trim_end_matches('/');
    target == normalized_rule
        || target
            .strip_prefix(normalized_rule)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NetworkTransport {
    Tcp,
    Udp,
}

#[derive(Debug, Clone)]
struct ParsedNetworkTarget {
    host: Option<String>,
    ip: Option<IpAddr>,
    port: Option<u16>,
    transport: Option<NetworkTransport>,
}

fn parse_network_target(target: &str) -> Option<ParsedNetworkTarget> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return None;
    }

    if let Ok(url) = Url::parse(trimmed) {
        let host = url.host_str().map(|s| s.to_string());
        let ip = host.as_deref().and_then(|s| s.parse::<IpAddr>().ok());
        let transport = match url.scheme() {
            "udp" => Some(NetworkTransport::Udp),
            "tcp" | "http" | "https" | "ws" | "wss" => Some(NetworkTransport::Tcp),
            _ => None,
        };
        return Some(ParsedNetworkTarget {
            host,
            ip,
            port: url.port_or_known_default(),
            transport,
        });
    }

    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        return Some(ParsedNetworkTarget {
            host: Some(trimmed.to_string()),
            ip: Some(ip),
            port: None,
            transport: None,
        });
    }

    if let Some((host, port)) = split_host_port(trimmed) {
        let ip = host.parse::<IpAddr>().ok();
        return Some(ParsedNetworkTarget {
            host: Some(host.to_string()),
            ip,
            port: Some(port),
            transport: None,
        });
    }

    Some(ParsedNetworkTarget {
        host: Some(trimmed.to_string()),
        ip: None,
        port: None,
        transport: None,
    })
}

fn split_host_port(target: &str) -> Option<(&str, u16)> {
    if let Some(rest) = target.strip_prefix('[') {
        let end = rest.find(']')?;
        let host = &rest[..end];
        let after = &rest[end + 1..];
        let port = after.strip_prefix(':')?.parse().ok()?;
        return Some((host, port));
    }

    let (host, port) = target.rsplit_once(':')?;
    if host.contains(':') {
        return None;
    }
    Some((host, port.parse().ok()?))
}

fn ip_matches_rule(ip: IpAddr, rule: &str) -> bool {
    if let Ok(net) = rule.parse::<IpNet>() {
        return net.contains(&ip);
    }
    rule.parse::<IpAddr>()
        .is_ok_and(|candidate| candidate == ip)
}

fn host_matches_rule(host: &str, rule: &str) -> bool {
    if host == rule {
        return true;
    }
    if (rule.contains('*') || rule.contains('?'))
        && let Ok(pattern) = glob::Pattern::new(rule)
    {
        return pattern.matches(host);
    }
    host.strip_suffix(rule)
        .is_some_and(|prefix| prefix.ends_with('.'))
}

/// Result of a dry-run ACL evaluation.
#[derive(Debug, Clone)]
pub struct DryRunResult {
    pub command_verdict: AclVerdict,
    pub filesystem_verdicts: Vec<(String, AclVerdict)>,
    pub network_verdicts: Vec<(String, AclVerdict)>,
    pub environment_verdicts: Vec<(String, AclVerdict)>,
    pub signal_verdicts: Vec<(String, AclVerdict)>,
    pub warnings: Vec<String>,
}

// ---------------------------------------------------------------------------
// SandboxShell — interactive sandboxed shell
// ---------------------------------------------------------------------------

pub struct SandboxShell {
    config: SandboxConfig,
    shell_path: String,
    log_trace: LogTrace,
}

impl SandboxShell {
    pub fn new(config: SandboxConfig, shell_path: &str) -> Result<Self> {
        Self::new_with_log_trace(config, shell_path, LogTrace::noop())
    }

    /// Creates a shell runner using the host's event policy.
    pub fn new_with_log_trace(
        config: SandboxConfig,
        shell_path: &str,
        log_trace: LogTrace,
    ) -> Result<Self> {
        Ok(SandboxShell {
            config,
            shell_path: shell_path.to_string(),
            log_trace,
        })
    }

    pub fn run(&mut self) -> Result<i32> {
        let sandbox_bin = std::env::current_exe().map_err(|e| {
            SandboxError::Execution(format!(
                "cannot locate product-os-model-sandbox binary: {e}"
            ))
        })?;

        let config_toml = toml::to_string(&self.config)
            .map_err(|e| SandboxError::Execution(format!("failed to serialize config: {e}")))?;

        let config_tmpfile = tempfile::Builder::new()
            .prefix("product-os-model-sandbox-config-")
            .suffix(".toml")
            .tempfile()
            .map_err(SandboxError::Io)?;
        std::fs::write(config_tmpfile.path(), &config_toml)?;

        let wrapper_script = self.generate_wrapper(
            &sandbox_bin.to_string_lossy(),
            &config_tmpfile.path().to_string_lossy(),
        );

        let wrapper_tmpfile = tempfile::Builder::new()
            .prefix("product-os-model-sandbox-rc-")
            .suffix(".sh")
            .tempfile()
            .map_err(SandboxError::Io)?;
        std::fs::write(wrapper_tmpfile.path(), &wrapper_script)?;

        let shell_name = std::path::Path::new(&self.shell_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        let mut child = if shell_name == "zsh" {
            let zdotdir = wrapper_tmpfile
                .path()
                .parent()
                .unwrap_or(std::path::Path::new("/tmp"));
            let zshrc_path = zdotdir.join(".zshrc");
            std::fs::write(&zshrc_path, &wrapper_script)?;

            let mut cmd = std::process::Command::new(&self.shell_path);
            cmd.env("ZDOTDIR", zdotdir);
            cmd.spawn().map_err(SandboxError::SpawnFailed)?
        } else {
            std::process::Command::new(&self.shell_path)
                .arg("--rcfile")
                .arg(wrapper_tmpfile.path())
                .spawn()
                .map_err(SandboxError::SpawnFailed)?
        };

        let status = child.wait().map_err(SandboxError::Io)?;
        let code = status.code().unwrap_or(1);

        logging::emit_shell(&self.log_trace, status.success());
        Ok(code)
    }

    fn generate_wrapper(&self, sandbox_bin: &str, config_path: &str) -> String {
        let shell_name = std::path::Path::new(&self.shell_path)
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        if shell_name == "zsh" {
            format!(
                r#"# product-os-model-sandbox shell wrapper (zsh)
__sandbox_preexec() {{
    local cmd="$1"
    [[ "$cmd" == __sandbox_* ]] && return 0
    "{sandbox_bin}" --config "{config_path}" __internal-check "$cmd" 2>/dev/null
    local result=$?
    if [ $result -ne 0 ]; then
        echo "[sandbox] Command denied: $cmd" >&2
        return 1
    fi
    return 0
}}
autoload -Uz add-zsh-hook
add-zsh-hook preexec __sandbox_preexec
PS1="[sandbox] %~ %# "
"#
            )
        } else {
            format!(
                r#"# product-os-model-sandbox shell wrapper (bash)
__sandbox_check() {{
    local cmd="$BASH_COMMAND"
    [[ "$cmd" == __sandbox_* ]] && return 0
    [[ "$cmd" == "trap "* ]] && return 0
    "{sandbox_bin}" --config "{config_path}" __internal-check "$cmd" 2>/dev/null
    local result=$?
    if [ $result -ne 0 ]; then
        echo "[sandbox] Command denied: $cmd" >&2
        return 1
    fi
    return 0
}}
trap '__sandbox_check' DEBUG
PS1="[sandbox] \$ "
"#
            )
        }
    }
}

#[cfg(test)]
fn create_os_sandbox(config: &SandboxConfig) -> Result<Box<dyn OsSandbox>> {
    create_os_sandbox_with_log_trace(config, &LogTrace::noop())
}

#[allow(unreachable_code)]
fn create_os_sandbox_with_log_trace(
    config: &SandboxConfig,
    log_trace: &LogTrace,
) -> Result<Box<dyn OsSandbox>> {
    let os_sandbox_enabled = config
        .sandbox
        .as_ref()
        .and_then(|s| s.os_sandbox)
        .unwrap_or(false);

    if !os_sandbox_enabled {
        return Ok(Box::new(sandbox_noop::NoopSandbox));
    }

    let restrictions = restrictions::ResolvedRestrictions::from_config(config);

    #[cfg(target_os = "linux")]
    {
        match sandbox_linux::LinuxSandbox::new_with_log_trace(&restrictions, log_trace) {
            Ok(s) => return Ok(Box::new(s)),
            Err(e) => {
                return Err(SandboxError::SandboxSetup(format!(
                    "Linux sandbox unavailable: {e}"
                )));
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        match sandbox_macos::MacOsSandbox::new_with_log_trace(&restrictions, log_trace) {
            Ok(s) => return Ok(Box::new(s)),
            Err(e) => {
                return Err(SandboxError::SandboxSetup(format!(
                    "macOS sandbox unavailable: {e}"
                )));
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        match sandbox_windows::WindowsSandbox::new_with_log_trace(&restrictions, log_trace) {
            Ok(s) => return Ok(Box::new(s)),
            Err(e) => {
                return Err(SandboxError::SandboxSetup(format!(
                    "Windows sandbox unavailable: {e}"
                )));
            }
        }
    }

    Err(SandboxError::SandboxSetup(
        "OS sandboxing is enabled but unsupported on this platform".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acl::AccessControlList;
    use crate::acl::port::{PortAcl, PortRange};
    use crate::config::builder::SandboxConfigBuilder;
    use crate::config::{NetworkConfig, SandboxConfig, SandboxSettings};

    fn sandbox_allow_echo() -> Sandbox {
        let config = SandboxConfigBuilder::new()
            .default_policy("deny")
            .allow("echo", &[])
            .build()
            .unwrap();
        Sandbox::new(config).unwrap()
    }

    fn sandbox_deny_rm() -> Sandbox {
        let config = SandboxConfigBuilder::new()
            .default_policy("deny")
            .deny("rm", &[])
            .allow("echo", &[])
            .build()
            .unwrap();
        Sandbox::new(config).unwrap()
    }

    #[test]
    fn execute_allowed_command() {
        let mut sandbox = sandbox_allow_echo();
        let result = sandbox.execute("echo", &["hello", "world"]).unwrap();
        assert_eq!(result.exit_code, 0);
        assert!(result.stdout.trim().contains("hello world"));
        assert_eq!(result.command, "echo");
        assert_eq!(result.args, vec!["hello", "world"]);
        assert_eq!(result.sandbox_type, "noop");
    }

    #[test]
    fn execute_denied_command() {
        let mut sandbox = sandbox_deny_rm();
        let result = sandbox.execute("rm", &["-rf", "/"]);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(
            matches!(err, SandboxError::CommandDenied { .. }),
            "expected CommandDenied, got {err:?}"
        );
    }

    #[test]
    fn resolved_command_deny_cannot_be_bypassed_by_bare_allow() {
        let candidates = process::resolve_command_path("echo");
        let Some(resolved) = candidates.get(1) else {
            // Platforms without an `echo` executable on PATH cannot exercise
            // alias resolution; the bare-name policy remains covered above.
            return;
        };
        let config = SandboxConfig {
            policy: Some(crate::config::PolicyConfig {
                default: Some("deny".into()),
                allow: Some(vec![crate::config::RuleConfig {
                    command: "echo".into(),
                    args: None,
                    message: None,
                }]),
                deny: Some(vec![crate::config::RuleConfig {
                    command: resolved.clone(),
                    args: None,
                    message: None,
                }]),
                prompt: None,
            }),
            ..Default::default()
        };
        let mut sandbox = Sandbox::new(config).unwrap();
        assert!(matches!(
            sandbox.execute("echo", &["must not run"]),
            Err(SandboxError::CommandDenied { .. })
        ));
    }

    #[test]
    fn default_deny_blocks_unknown_command() {
        let config = SandboxConfigBuilder::new()
            .default_policy("deny")
            .build()
            .unwrap();
        let mut sandbox = Sandbox::new(config).unwrap();

        let result = sandbox.execute("unknown-cmd-xyz", &[]);
        assert!(matches!(result, Err(SandboxError::CommandDenied { .. })));
    }

    #[test]
    fn execution_result_has_duration() {
        let mut sandbox = sandbox_allow_echo();
        let result = sandbox.execute("echo", &["timing"]).unwrap();
        assert!(result.duration.as_nanos() > 0);
    }

    #[test]
    fn execute_streaming_allowed_command() {
        let mut sandbox = sandbox_allow_echo();
        let result = sandbox.execute_streaming("echo", &["streamed"]).unwrap();
        assert_eq!(result.exit_code, 0);
        assert!(result.stdout.trim().contains("streamed"));
    }

    #[test]
    fn execute_in_dir_records_stats_and_audit() {
        let mut sandbox = sandbox_allow_echo();
        let dir = tempfile::tempdir().unwrap();
        let before = sandbox.state().stats.commands_allowed;

        let result = sandbox
            .execute_in_dir("echo", &["hello"], dir.path())
            .unwrap();

        assert_eq!(result.exit_code, 0);
        assert_eq!(sandbox.state().stats.commands_allowed, before + 1);
        assert!(
            sandbox
                .state()
                .audit_log
                .iter()
                .any(|entry| entry.category == AuditCategory::Command && entry.verdict == "allow")
        );
    }

    #[test]
    fn network_acl_denies_host_rules() {
        let config = SandboxConfig {
            network: Some(NetworkConfig {
                hosts: Some(AccessControlList {
                    allow: None,
                    deny: Some(vec!["*.blocked.example".into()]),
                    default: None,
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut sandbox = Sandbox::new(config).unwrap();
        let err = sandbox
            .check_network_connect("https://api.blocked.example/v1")
            .unwrap_err();
        assert!(matches!(err, SandboxError::AclDenied { .. }));
    }

    #[test]
    fn network_acl_denies_ip_rules() {
        let config = SandboxConfig {
            network: Some(NetworkConfig {
                ip_addresses: Some(AccessControlList {
                    allow: None,
                    deny: Some(vec!["10.0.0.0/8".into()]),
                    default: None,
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut sandbox = Sandbox::new(config).unwrap();
        let err = sandbox.check_network_connect("10.1.2.3").unwrap_err();
        assert!(matches!(err, SandboxError::AclDenied { .. }));
    }

    #[test]
    fn network_acl_allows_ip_allowlist_match() {
        let config = SandboxConfig {
            network: Some(NetworkConfig {
                ip_addresses: Some(AccessControlList {
                    allow: Some(vec!["10.0.0.0/8".into()]),
                    deny: None,
                    default: None,
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut sandbox = Sandbox::new(config).unwrap();
        sandbox.check_network_connect("10.1.2.3").unwrap();
    }

    #[test]
    fn network_acl_denies_tcp_port_rules() {
        let config = SandboxConfig {
            network: Some(NetworkConfig {
                tcp_ports: Some(PortAcl {
                    allow: None,
                    deny: Some(vec![PortRange::Single(22)]),
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut sandbox = Sandbox::new(config).unwrap();
        let err = sandbox
            .check_network_connect("tcp://example.com:22")
            .unwrap_err();
        assert!(matches!(err, SandboxError::AclDenied { .. }));
    }

    #[test]
    fn network_acl_denies_udp_port_rules() {
        let config = SandboxConfig {
            network: Some(NetworkConfig {
                udp_ports: Some(PortAcl {
                    allow: None,
                    deny: Some(vec![PortRange::Single(53)]),
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut sandbox = Sandbox::new(config).unwrap();
        let err = sandbox
            .check_network_connect("udp://8.8.8.8:53")
            .unwrap_err();
        assert!(matches!(err, SandboxError::AclDenied { .. }));
    }

    // ---- Phase 5 cross-platform tests ----

    #[test]
    fn os_sandbox_disabled_returns_noop() {
        let config = SandboxConfig {
            sandbox: Some(SandboxSettings {
                os_sandbox: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        };
        let sandbox = create_os_sandbox(&config).unwrap();
        assert_eq!(sandbox.name(), "noop");
    }

    #[test]
    fn os_sandbox_none_returns_noop() {
        let config = SandboxConfig::default();
        let sandbox = create_os_sandbox(&config).unwrap();
        assert_eq!(sandbox.name(), "noop");
    }

    #[test]
    fn os_sandbox_enabled_returns_platform_sandbox() {
        let config = SandboxConfig {
            sandbox: Some(SandboxSettings {
                os_sandbox: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        };
        let sandbox = create_os_sandbox(&config).unwrap();

        // On each platform we expect the native sandbox (or noop if
        // capabilities are unavailable and fallback kicked in).
        #[cfg(target_os = "macos")]
        assert_eq!(sandbox.name(), "macos-seatbelt");

        #[cfg(target_os = "linux")]
        assert!(
            sandbox.name().starts_with("linux-") || sandbox.name() == "noop",
            "unexpected sandbox name: {}",
            sandbox.name()
        );

        #[cfg(target_os = "windows")]
        assert!(
            sandbox.name() == "windows-job-object" || sandbox.name() == "noop",
            "unexpected sandbox name: {}",
            sandbox.name()
        );

        // On unsupported platforms it falls back to noop.
        #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
        assert_eq!(sandbox.name(), "noop");
    }

    // ---- Custom PromptBackend injection tests ----

    use crate::prompt::{PromptBackend, PromptContext, PromptResponse};

    struct AlwaysAllowBackend;

    impl PromptBackend for AlwaysAllowBackend {
        fn confirm(&self, _prompt_text: &str) -> crate::error::Result<bool> {
            Ok(true)
        }
        fn prompt_access(&self, _ctx: &PromptContext) -> crate::error::Result<PromptResponse> {
            Ok(PromptResponse::AllowOnce)
        }
    }

    struct AlwaysDenyBackend;

    impl PromptBackend for AlwaysDenyBackend {
        fn confirm(&self, _prompt_text: &str) -> crate::error::Result<bool> {
            Ok(false)
        }
        fn prompt_access(&self, _ctx: &PromptContext) -> crate::error::Result<PromptResponse> {
            Ok(PromptResponse::Deny)
        }
    }

    #[test]
    fn new_with_prompter_allow_backend_permits_prompted_command() {
        let config = SandboxConfigBuilder::new()
            .default_policy("prompt")
            .build()
            .unwrap();
        let prompter =
            Prompter::new_with_backend(CacheMode::CacheByFullCommand, Box::new(AlwaysAllowBackend));
        let mut sandbox = Sandbox::new_with_prompter(config, prompter).unwrap();

        let result = sandbox.execute("echo", &["allowed"]);
        assert!(result.is_ok(), "expected Ok, got {:?}", result.err());
        assert_eq!(result.unwrap().exit_code, 0);
    }

    #[test]
    fn new_with_prompter_deny_backend_blocks_prompted_command() {
        let config = SandboxConfigBuilder::new()
            .default_policy("prompt")
            .build()
            .unwrap();
        let prompter =
            Prompter::new_with_backend(CacheMode::CacheByFullCommand, Box::new(AlwaysDenyBackend));
        let mut sandbox = Sandbox::new_with_prompter(config, prompter).unwrap();

        let result = sandbox.execute("echo", &["blocked"]);
        assert!(result.is_err());
        assert!(matches!(
            result.unwrap_err(),
            SandboxError::CommandDenied { .. }
        ));
    }

    #[test]
    fn new_with_prompter_explicit_allow_bypasses_backend() {
        let config = SandboxConfigBuilder::new()
            .default_policy("prompt")
            .allow("echo", &[])
            .build()
            .unwrap();
        let prompter =
            Prompter::new_with_backend(CacheMode::CacheByFullCommand, Box::new(AlwaysDenyBackend));
        let mut sandbox = Sandbox::new_with_prompter(config, prompter).unwrap();

        let result = sandbox.execute("echo", &["should-pass"]);
        assert!(
            result.is_ok(),
            "explicit allow rule should bypass the deny backend"
        );
    }
}

#[cfg(all(test, feature = "gateway"))]
mod diagnostic_tests {
    use super::*;
    use crate::config::{SandboxSettings, builder::SandboxConfigBuilder};
    use crate::logging::tests::Capture;
    use std::sync::Arc;

    struct Deny;
    impl crate::prompt::PromptBackend for Deny {
        fn confirm(&self, _: &str) -> Result<bool> {
            Ok(false)
        }
        fn prompt_access(
            &self,
            _: &crate::prompt::PromptContext,
        ) -> Result<crate::prompt::PromptResponse> {
            Ok(crate::prompt::PromptResponse::Deny)
        }
    }

    #[test]
    fn diagnostic_sandbox_actual_policy_and_audit_failure_continue_safely() {
        let capture = Arc::new(Capture::default());
        let log = LogTrace::from_arc(capture.clone());
        let mut config = SandboxConfigBuilder::new()
            .default_policy("deny")
            .build()
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        config.sandbox = Some(SandboxSettings {
            os_sandbox: Some(false),
            audit: Some(crate::state::AuditConfig {
                log_file: Some(
                    dir.path()
                        .join("PRIVATE_missing_parent/audit.jsonl")
                        .to_string_lossy()
                        .into(),
                ),
                ..Default::default()
            }),
            ..Default::default()
        });
        let mut sandbox = Sandbox::new_with_log_trace(config, log.clone()).unwrap();
        assert!(matches!(
            sandbox.check_policy("PRIVATE_missing_command", &["PRIVATE_argument"]),
            Err(SandboxError::CommandDenied { .. })
        ));
        assert_eq!(sandbox.state.audit_log.len(), 1);
        let records = capture.0.lock().unwrap();
        assert!(records.iter().any(|r| r.1 == "rule_denied"));
        assert!(records.iter().any(|r| r.1 == "audit_path_missing"));
        drop(records);
        let config = SandboxConfigBuilder::new()
            .default_policy("prompt")
            .build()
            .unwrap();
        let prompter = Prompter::new_with_backend(CacheMode::CacheByFullCommand, Box::new(Deny));
        let mut sandbox = Sandbox::new_with_prompter_and_log_trace(config, prompter, log).unwrap();
        assert!(matches!(
            sandbox.check_policy("PRIVATE_missing_command", &[]),
            Err(SandboxError::CommandDenied { .. })
        ));
        assert!(
            capture
                .0
                .lock()
                .unwrap()
                .iter()
                .any(|r| r.1 == "prompt_denied")
        );
    }
    #[test]
    fn diagnostic_sandbox_process_spawn_paths_preserve_error() {
        let capture = Arc::new(Capture::default());
        let config = SandboxConfigBuilder::new()
            .default_policy("allow")
            .build()
            .unwrap();
        let mut sandbox =
            Sandbox::new_with_log_trace(config, LogTrace::from_arc(capture.clone())).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("PRIVATE_missing_executable");
        let command = missing.to_str().unwrap();
        for result in [
            sandbox.execute(command, &[]),
            sandbox.execute_streaming(command, &[]),
            sandbox.execute_in_dir_with_stdin(command, &[], dir.path(), b"PRIVATE stdin"),
            sandbox.execute_in_dir_with_timeout(
                command,
                &[],
                dir.path(),
                Duration::from_millis(10),
            ),
        ] {
            assert!(matches!(result, Err(SandboxError::SpawnFailed(_))));
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(
            records
                .iter()
                .filter(|r| r.1 == "spawn_or_collect_failed")
                .count(),
            4
        );
        assert_eq!(records.iter().filter(|r| r.2 == "spawn").count(), 4);
    }

    #[cfg(unix)]
    #[test]
    fn diagnostic_sandbox_idle_timeout_reports_observed_output_counts() {
        use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};
        use std::sync::Mutex;

        #[derive(Default)]
        struct Counts(Mutex<Option<(u64, u64)>>);
        impl EventHook for Counts {
            fn emit(&self, event: &Event<'_>) -> std::result::Result<(), EmitError> {
                event.validate().unwrap();
                if event.descriptor.code.as_str() == "product_os.model_sandbox.execution.failed" {
                    let count = |key| {
                        event.fields.iter().find_map(|field| {
                            if field.key == key {
                                if let FieldValue::Count(value) = field.value {
                                    return Some(value);
                                }
                            }
                            None
                        })
                    };
                    *self.0.lock().unwrap() = Some((
                        count("stdout_bytes").unwrap(),
                        count("stderr_bytes").unwrap(),
                    ));
                }
                Ok(())
            }
        }
        let capture = Arc::new(Counts::default());
        let mut config = SandboxConfigBuilder::new()
            .default_policy("allow")
            .build()
            .unwrap();
        config.resources = Some(crate::config::ResourceConfig {
            idle_timeout_seconds: Some(1),
            ..Default::default()
        });
        let mut sandbox =
            Sandbox::new_with_log_trace(config, LogTrace::from_arc(capture.clone())).unwrap();
        let result = sandbox.execute("/bin/sh", &["-c", "printf abc; printf defg >&2; sleep 5"]);
        assert!(matches!(result, Err(SandboxError::IdleTimeout(_))));
        assert_eq!(*capture.0.lock().unwrap(), Some((3, 4)));
    }

    #[cfg(unix)]
    #[test]
    fn diagnostic_sandbox_process_real_deadlines_and_cancellation() {
        let capture = Arc::new(Capture::default());
        let config = SandboxConfigBuilder::new()
            .default_policy("allow")
            .build()
            .unwrap();
        let mut sandbox =
            Sandbox::new_with_log_trace(config, LogTrace::from_arc(capture.clone())).unwrap();
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            sandbox.execute_in_dir_with_timeout(
                "/bin/sleep",
                &["2"],
                dir.path(),
                Duration::from_millis(20)
            ),
            Err(SandboxError::Timeout(_))
        ));
        sandbox.set_cancellation_flag(Arc::new(AtomicBool::new(true)));
        assert!(matches!(
            sandbox.execute("/bin/sleep", &["2"]),
            Err(SandboxError::Cancelled)
        ));
        sandbox.cancellation = None;
        sandbox.config.resources = Some(crate::config::ResourceConfig {
            idle_timeout_seconds: Some(0),
            ..Default::default()
        });
        assert!(matches!(
            sandbox.execute("/bin/sleep", &["2"]),
            Err(SandboxError::IdleTimeout(_))
        ));
        let records = capture.0.lock().unwrap();
        assert!(records.iter().any(|r| r.1 == "wall_timeout"));
        assert!(records.iter().any(|r| r.1 == "idle_timeout"));
        assert!(
            records.iter().any(
                |r| r.1 == "cancelled" && r.3 == product_os_log_trace::tracing::EventLevel::Info
            )
        );
    }

    struct DecisionBackend {
        mode: u8,
        calls: Arc<std::sync::atomic::AtomicUsize>,
    }
    impl crate::prompt::PromptBackend for DecisionBackend {
        fn confirm(&self, _: &str) -> Result<bool> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if self.mode == 2 {
                Err(SandboxError::Policy("PRIVATE backend error".into()))
            } else {
                Ok(self.mode == 1)
            }
        }
        fn prompt_access(
            &self,
            _: &crate::prompt::PromptContext,
        ) -> Result<crate::prompt::PromptResponse> {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            match self.mode {
                2 => Err(SandboxError::Policy("PRIVATE backend error".into())),
                1 => Ok(crate::prompt::PromptResponse::AllowSession),
                _ => Ok(crate::prompt::PromptResponse::Deny),
            }
        }
    }

    #[test]
    fn diagnostic_sandbox_decisions_prompt_cache_failures_and_acl() {
        use crate::config::{DenyAction, PermissionsConfig};
        use std::sync::atomic::{AtomicUsize, Ordering};
        for mode in [0, 1, 2] {
            let capture = Arc::new(Capture::default());
            let calls = Arc::new(AtomicUsize::new(0));
            let mut config = SandboxConfigBuilder::new()
                .default_policy("prompt")
                .build()
                .unwrap();
            config.sandbox = Some(SandboxSettings {
                os_sandbox: Some(false),
                on_deny: Some(DenyAction::Prompt),
                ..Default::default()
            });
            config.permissions = Some(PermissionsConfig {
                file_read: Some(false),
                ..Default::default()
            });
            let prompter = Prompter::new_with_backend(
                CacheMode::CacheByFullCommand,
                Box::new(DecisionBackend {
                    mode,
                    calls: calls.clone(),
                }),
            );
            let mut sandbox = Sandbox::new_with_prompter_and_log_trace(
                config,
                prompter,
                LogTrace::from_arc(capture.clone()),
            )
            .unwrap();
            let command = sandbox.check_policy("PRIVATE_no_command", &[]);
            let file = sandbox.check_file_read(Path::new("/PRIVATE_target"));
            match mode {
                0 => {
                    assert!(matches!(command, Err(SandboxError::CommandDenied { .. })));
                    assert!(matches!(file, Err(SandboxError::AclDenied { .. })));
                    assert!(
                        capture
                            .0
                            .lock()
                            .unwrap()
                            .iter()
                            .any(|r| r.1 == "acl_prompt_denied")
                    );
                }
                1 => {
                    assert!(command.is_ok() && file.is_ok());
                    sandbox.check_policy("PRIVATE_no_command", &[]).unwrap();
                    sandbox
                        .check_file_read(Path::new("/PRIVATE_target"))
                        .unwrap();
                    assert_eq!(
                        calls.load(Ordering::SeqCst),
                        2,
                        "second decisions use caches"
                    );
                    assert!(
                        capture
                            .0
                            .lock()
                            .unwrap()
                            .iter()
                            .any(|r| r.1 == "acl_prompt_allowed"
                                && r.3 == product_os_log_trace::tracing::EventLevel::Debug)
                    );
                }
                _ => {
                    assert!(matches!(command, Err(SandboxError::Policy(_))));
                    assert!(matches!(file, Err(SandboxError::Policy(_))));
                    assert_eq!(
                        capture
                            .0
                            .lock()
                            .unwrap()
                            .iter()
                            .filter(|r| r.1 == "prompt_policy_failed"
                                && r.3 == product_os_log_trace::tracing::EventLevel::Error)
                            .count(),
                        2
                    );
                }
            }
            assert!(capture.1.lock().unwrap().iter().any(|fields| {
                fields.contains(&("category".into(), "file_read".into()))
                    && fields.contains(&("rule_source".into(), "permissions".into()))
            }));
        }
    }

    #[test]
    fn diagnostic_sandbox_acl_rule_families_and_unparsed_network() {
        let capture = Arc::new(Capture::default());
        let config = SandboxConfigBuilder::new()
            .default_policy("allow")
            .build()
            .unwrap();
        let mut sandbox =
            Sandbox::new_with_log_trace(config, LogTrace::from_arc(capture.clone())).unwrap();
        for source in [
            "permissions",
            "filesystem.deny",
            "filesystem.allow",
            "network.hosts.deny",
            "network.hosts.allow",
            "network.ip_addresses.deny",
            "network.ip_addresses.allow",
            "network.tcp_ports.deny",
            "network.udp_ports.deny",
            "PRIVATE_unknown_rule",
        ] {
            assert!(matches!(
                sandbox.handle_acl_denied(
                    AuditCategory::FileRead,
                    "PRIVATE_target",
                    "PRIVATE_detail",
                    source
                ),
                Err(SandboxError::AclDenied { .. })
            ));
        }
        sandbox.check_network_connect("").unwrap();
        sandbox
            .check_file_read(Path::new("/PRIVATE_nonexistent"))
            .unwrap();
        sandbox.check_policy("PRIVATE_no_command", &[]).unwrap();
        let records = capture.0.lock().unwrap();
        assert!(records.iter().any(|r| r.1 == "network_unparsed_allowed"
            && r.3 == product_os_log_trace::tracing::EventLevel::Warn));
        assert!(records.iter().any(|r| r.1 == "acl_allowed"));
        assert!(records.iter().any(|r| r.1 == "rule_allowed"));
        assert!(
            capture
                .1
                .lock()
                .unwrap()
                .iter()
                .any(|fields| fields.contains(&("rule_source".into(), "other".into())))
        );
    }

    #[cfg(unix)]
    #[test]
    fn diagnostic_sandbox_resolved_alias_denial() {
        let capture = Arc::new(Capture::default());
        let candidates = process::resolve_command_path("echo");
        let resolved = candidates
            .get(1)
            .expect("Unix fixture requires echo on PATH");
        let config = SandboxConfigBuilder::new()
            .default_policy("deny")
            .allow("echo", &[])
            .deny(resolved, &[])
            .build()
            .unwrap();
        let mut sandbox =
            Sandbox::new_with_log_trace(config, LogTrace::from_arc(capture.clone())).unwrap();
        assert!(matches!(
            sandbox.check_policy("echo", &["PRIVATE_arg"]),
            Err(SandboxError::CommandDenied { .. })
        ));
        assert!(
            capture
                .0
                .lock()
                .unwrap()
                .iter()
                .any(|r| r.1 == "resolved_rule_denied")
        );
    }
}
