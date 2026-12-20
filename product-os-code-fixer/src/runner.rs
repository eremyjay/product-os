//! Command runner abstraction: sandbox (product-os-cli-sandbox) or std::process fallback.

use std::path::Path;

/// Result of running a command: stdout, stderr, exit code, and success flag.
#[derive(Debug, Clone)]
pub struct RunOutput {
    pub stdout: String,
    pub stderr: String,
    #[allow(dead_code)]
    pub exit_code: i32,
    pub success: bool,
}

/// Abstraction for running commands (sandboxed or not). Phase 3 checkers use this.
/// Not Send + Sync when using sandbox (sandbox holds interactive prompter).
pub trait CommandRunner {
    /// Run a command with optional working directory. Returns combined output and exit code.
    fn run(
        &mut self,
        cmd: &str,
        args: &[&str],
        cwd: Option<&Path>,
    ) -> Result<RunOutput, Box<dyn std::error::Error + Send + Sync>>;
}

/// Runner that uses `std::process::Command` with no sandbox.
pub struct FallbackRunner;

impl FallbackRunner {
    pub fn new() -> Self {
        Self
    }
}

impl Default for FallbackRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl CommandRunner for FallbackRunner {
    fn run(
        &mut self,
        cmd: &str,
        args: &[&str],
        cwd: Option<&Path>,
    ) -> Result<RunOutput, Box<dyn std::error::Error + Send + Sync>> {
        let mut command = std::process::Command::new(cmd);
        command.args(args);
        if let Some(dir) = cwd {
            command.current_dir(dir);
        }
        command.stdout(std::process::Stdio::piped());
        command.stderr(std::process::Stdio::piped());

        let started = std::time::Instant::now();
        let result = command.output();
        use crate::logging::{observe, Observation, OPERATION_FAILED, PROCESS_FINISHED};
        let duration_ms = Some(started.elapsed().as_millis().min(u64::MAX as u128) as u64);
        let (descriptor, reason, explanation, outcome, cause) = match &result {
            Ok(output) if output.status.success() => (&PROCESS_FINISHED, "exit_success", "The process exited successfully and its output was collected.", "completed", None),
            Ok(_) => (&OPERATION_FAILED, "exit_unsuccessful", "The process exited without a successful status. Its output is available to the caller.", "failed", None),
            Err(error) => (&OPERATION_FAILED, "process_failed", "The operating system could not return the process output. Check executable and working-directory availability.", "failed", Some(crate::logging::io_reason(error))),
        };
        observe(
            descriptor,
            Observation {
                reason,
                explanation,
                stage: "process",
                outcome,
                cause,
                checker: None,
                findings: None,
                duration_ms,
            },
        );
        let output = result.map_err(|e| format!("failed to run {}: {}", cmd, e))?;
        let exit_code = output.status.code().unwrap_or(-1);

        Ok(RunOutput {
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            exit_code,
            success: output.status.success(),
        })
    }
}

#[cfg(feature = "sandbox")]
mod sandbox_runner {
    use super::{CommandRunner, RunOutput};
    use std::path::Path;

    /// Sandbox config for code-fixer: default allowlist (cargo, rustfmt, clippy) and permissions.
    pub fn default_sandbox_config(
    ) -> Result<product_os_model_sandbox::SandboxConfig, Box<dyn std::error::Error + Send + Sync>>
    {
        let config = product_os_model_sandbox::SandboxConfigBuilder::new()
            .default_policy("deny")
            .allow("cargo", &[])
            .allow("rustfmt", &[])
            .allow("rustfmt", &["--edition", "2021"])
            .allow("clippy", &[])
            .allow_network(true)
            .allow_file_read(true)
            .allow_file_write(true)
            .allow_process_spawn(true)
            .allow_env_access(true)
            .build()?;
        Ok(config)
    }

    /// Load sandbox config from a file (TOML/YAML/JSON by extension).
    pub fn load_sandbox_config_from_file(
        path: &Path,
    ) -> Result<product_os_model_sandbox::SandboxConfig, Box<dyn std::error::Error + Send + Sync>>
    {
        let config = product_os_model_sandbox::config::file::from_file(path)?;
        Ok(config)
    }

    fn observe_directory_failure(stage: &'static str, error: &std::io::Error) {
        use crate::logging::{observe, Observation, OPERATION_FAILED};
        observe(&OPERATION_FAILED, Observation {
            reason: "working_directory_failed",
            explanation: "The sandbox runner could not access or restore the process working directory. Check the directory state before further execution.",
            stage, outcome: "failed", cause: Some(crate::logging::io_reason(error)),
            checker: None, findings: None, duration_ms: None,
        });
    }

    /// Runner that uses product-os-cli-sandbox. Commands run in the given cwd by changing
    /// process current dir before execute (sandbox API does not take cwd).
    pub struct SandboxRunner {
        sandbox: product_os_model_sandbox::Sandbox,
    }

    impl SandboxRunner {
        pub fn new_with_log_trace(
            config: product_os_model_sandbox::SandboxConfig,
            log_trace: product_os_log_trace::LogTrace,
        ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
            let sandbox = product_os_model_sandbox::Sandbox::new_with_log_trace(config, log_trace)?;
            Ok(Self { sandbox })
        }
    }

    impl CommandRunner for SandboxRunner {
        fn run(
            &mut self,
            cmd: &str,
            args: &[&str],
            cwd: Option<&Path>,
        ) -> Result<RunOutput, Box<dyn std::error::Error + Send + Sync>> {
            let original = if let Some(dir) = cwd {
                let original = std::env::current_dir().inspect_err(|error| {
                    observe_directory_failure("current_directory", error);
                })?;
                std::env::set_current_dir(dir).inspect_err(|error| {
                    observe_directory_failure("set_directory", error);
                })?;
                Some(original)
            } else {
                None
            };

            let result = self.sandbox.execute(cmd, args);

            if let Some(original) = original {
                if let Err(error) = std::env::set_current_dir(original) {
                    observe_directory_failure("restore_directory", &error);
                    if result.is_ok() {
                        return Err(error.into());
                    }
                }
            }

            let exec = result.map_err(|e| format!("sandbox execute: {}", e))?;
            Ok(RunOutput {
                stdout: exec.stdout,
                stderr: exec.stderr,
                exit_code: exec.exit_code,
                success: exec.exit_code == 0,
            })
        }
    }
}

#[cfg(feature = "sandbox")]
pub use sandbox_runner::{default_sandbox_config, load_sandbox_config_from_file, SandboxRunner};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_runner_cargo_version() {
        let mut r = FallbackRunner::new();
        let out = r.run("cargo", &["--version"], None).unwrap();
        assert!(out.success, "cargo --version should succeed");
        assert!(
            out.stdout.to_lowercase().contains("cargo"),
            "stdout should contain 'cargo', got: {}",
            out.stdout
        );
    }

    #[cfg(feature = "sandbox")]
    #[test]
    fn sandbox_runner_cargo_version() {
        #[derive(Default)]
        struct Capture(std::sync::Mutex<Vec<String>>);
        impl product_os_log_trace::EventHook for Capture {
            fn emit(
                &self,
                event: &product_os_log_trace::Event<'_>,
            ) -> Result<(), product_os_log_trace::EmitError> {
                event.validate().unwrap();
                self.0
                    .lock()
                    .unwrap()
                    .push(event.descriptor.code.as_str().to_string());
                Ok(())
            }
        }
        let capture = std::sync::Arc::new(Capture::default());
        let config = default_sandbox_config().unwrap();
        let mut r = SandboxRunner::new_with_log_trace(
            config,
            product_os_log_trace::LogTrace::from_arc(capture.clone()),
        )
        .unwrap();
        let out = r.run("cargo", &["--version"], None).unwrap();
        assert!(out.success, "cargo --version in sandbox should succeed");
        assert!(capture
            .0
            .lock()
            .unwrap()
            .iter()
            .any(|code| code == "product_os.model_sandbox.execution.completed"));
        assert!(
            out.stdout.to_lowercase().contains("cargo"),
            "stdout should contain 'cargo', got: {}",
            out.stdout
        );
    }
}
