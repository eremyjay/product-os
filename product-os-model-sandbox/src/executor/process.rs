use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use crate::config::environment::EnvironmentConfig;
use crate::error::SandboxError;

use super::{ExecutionResult, OsSandbox};

#[derive(Default)]
pub(crate) struct OutputCounts {
    stdout: Arc<AtomicU64>,
    stderr: AtomicU64,
    cleanup_detail: Mutex<Option<&'static str>>,
    pty_timeout: Mutex<Option<Duration>>,
}

impl OutputCounts {
    pub(crate) fn snapshot(&self) -> (u64, u64) {
        (
            self.stdout.load(Ordering::Acquire),
            self.stderr.load(Ordering::Acquire),
        )
    }

    pub(crate) fn cleanup_detail(&self) -> Option<&'static str> {
        *self
            .cleanup_detail
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    pub(crate) fn pty_timeout(&self) -> Option<Duration> {
        *self
            .pty_timeout
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn record_pty_timeout(&self, timeout: Duration) {
        *self
            .pty_timeout
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(timeout);
    }

    fn record_cleanup_detail(&self, detail: &'static str) {
        *self
            .cleanup_detail
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(detail);
    }
}

#[derive(Debug, Clone)]
pub struct PreparedCommand {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<std::path::PathBuf>,
    pub env: Option<HashMap<String, String>>,
}

/// Resolve a command to its absolute path using `which`, returning both the
/// bare name and the resolved path as candidates for ACL checking.
pub fn resolve_command_path(cmd: &str) -> Vec<String> {
    let mut candidates = vec![cmd.to_string()];
    if let Ok(resolved) = which::which(cmd) {
        let resolved_str = resolved.to_string_lossy().to_string();
        if resolved_str != cmd {
            candidates.push(resolved_str);
        }
    }
    candidates
}

/// Build a filtered environment map from the current process environment,
/// applying the allow/deny patterns and forced overrides from `EnvironmentConfig`.
pub fn build_env_filter(env_config: &EnvironmentConfig) -> HashMap<String, String> {
    let mut result = HashMap::new();

    let allow_patterns: Vec<&str> = env_config
        .allow
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|s| s.as_str())
        .collect();

    let deny_patterns: Vec<&str> = env_config
        .deny
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|s| s.as_str())
        .collect();

    for (key, value) in std::env::vars() {
        if matches_any_pattern(&key, &deny_patterns) {
            continue;
        }

        if allow_patterns.is_empty() || matches_any_pattern(&key, &allow_patterns) {
            result.insert(key, value);
        }
    }

    if let Some(ref overrides) = env_config.set {
        for ov in overrides {
            result.insert(ov.name.clone(), ov.value.clone());
        }
    }

    result
}

/// Set up environment variables for recursive subprocess enforcement.
/// When enabled, child processes will be routed through the sandbox binary.
pub fn setup_recursive_env(env: &mut HashMap<String, String>, config_path: Option<&str>) {
    if let Ok(sandbox_bin) = std::env::current_exe() {
        let bin_str = sandbox_bin.to_string_lossy().to_string();
        env.insert(
            "PRODUCT_OS_MODEL_SANDBOX_WRAPPER".to_string(),
            bin_str.clone(),
        );
        env.insert(
            "PRODUCT_OS_CLI_SANDBOX_WRAPPER".to_string(),
            bin_str.clone(),
        );

        if let Some(path) = config_path {
            env.insert(
                "PRODUCT_OS_MODEL_SANDBOX_RECURSIVE_CONFIG".to_string(),
                path.to_string(),
            );
            env.insert(
                "PRODUCT_OS_CLI_SANDBOX_RECURSIVE_CONFIG".to_string(),
                path.to_string(),
            );
        }

        if let Some(existing_path) = env.get("PATH").cloned()
            && let Some(parent) = sandbox_bin.parent()
        {
            let parent_path = parent.to_path_buf();
            let existing_paths = std::env::split_paths(&existing_path).collect::<Vec<_>>();
            if !existing_paths.iter().any(|p| p == &parent_path)
                && let Ok(joined) =
                    std::env::join_paths(std::iter::once(parent_path).chain(existing_paths))
            {
                env.insert("PATH".to_string(), joined.to_string_lossy().to_string());
            }
        }
    }
}

fn matches_any_pattern(name: &str, patterns: &[&str]) -> bool {
    for pattern in patterns {
        if pattern.contains('*') || pattern.contains('?') {
            if let Ok(pat) = glob::Pattern::new(pattern)
                && pat.matches(name)
            {
                return true;
            }
        } else if *pattern == name {
            return true;
        }
    }
    false
}

/// Build and spawn a `std::process::Command`, applying OS sandbox restrictions.
///
/// The spawn lifecycle is:
/// 1. Check `os_sandbox.wrap_command()` -- if `Some`, rewrite the program and
///    prepend args (e.g. macOS `sandbox-exec -p <profile>`).
/// 2. Call `os_sandbox.apply(&mut command)` -- mutate the `Command` pre-spawn
///    (e.g. Linux `pre_exec` for seccomp/Landlock).
/// 3. Spawn the child process.
/// 4. Call `os_sandbox.post_spawn(&child)` -- post-spawn hooks (e.g. Windows
///    Job Object assignment).
pub fn spawn_command(
    cmd: &str,
    args: &[&str],
    working_dir: Option<&Path>,
    env_filter: Option<&HashMap<String, String>>,
    env_overrides: Option<&[(String, String)]>,
    os_sandbox: &dyn OsSandbox,
) -> Result<Child, SandboxError> {
    spawn_command_observed(
        cmd,
        args,
        working_dir,
        env_filter,
        env_overrides,
        os_sandbox,
        None,
        &mut "spawn",
        &OutputCounts::default(),
    )
}

/// Retain setup stages and cleanup evidence for the caller's diagnostic hook.
#[allow(clippy::too_many_arguments)]
pub(crate) fn spawn_command_observed(
    cmd: &str,
    args: &[&str],
    working_dir: Option<&Path>,
    env_filter: Option<&HashMap<String, String>>,
    env_overrides: Option<&[(String, String)]>,
    os_sandbox: &dyn OsSandbox,
    stdin_body: Option<&[u8]>,
    stage: &mut &'static str,
    counts: &OutputCounts,
) -> Result<Child, SandboxError> {
    *stage = "process_prepare";
    let prepared = prepare_command(
        cmd,
        args,
        working_dir,
        env_filter,
        env_overrides,
        os_sandbox,
    );

    let mut command = Command::new(&prepared.program);
    command.args(&prepared.args);

    if let Some(ref dir) = prepared.cwd {
        command.current_dir(dir);
    }

    if let Some(ref env) = prepared.env {
        command.env_clear();
        for (k, v) in env {
            command.env(k, v);
        }
    }

    if stdin_body.is_some() {
        command.stdin(Stdio::piped());
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());

    *stage = "sandbox_apply";
    configure_process_group(&mut command)?;
    os_sandbox.apply(&mut command)?;

    *stage = "spawn";
    let mut child = command.spawn().map_err(SandboxError::SpawnFailed)?;
    *stage = "sandbox_post_spawn";
    if let Err(error) = os_sandbox.post_spawn(&child) {
        cleanup_failed_setup(&mut child, counts);
        return Err(error);
    }
    if let Some(body) = stdin_body {
        *stage = "stdin_write";
        if let Some(mut stdin) = child.stdin.take()
            && let Err(error) = stdin.write_all(body)
        {
            cleanup_failed_setup(&mut child, counts);
            return Err(SandboxError::Io(error));
        }
    }
    Ok(child)
}

fn cleanup_failed_setup(child: &mut Child, counts: &OutputCounts) {
    // The child was created in its own process group where supported.
    let group_killed = kill_process(child.id()).is_ok();
    // A child can move out of its original process group.
    let direct_killed = child.kill().is_ok();
    let detail = if direct_killed {
        match child.wait() {
            Ok(_) if group_killed => {
                "The process-group termination request succeeded and the direct child was reaped."
            }
            Ok(_) => {
                "Group termination failed. The direct child was terminated and reaped. Descendant cleanup is unconfirmed."
            }
            Err(_) => {
                "Termination was requested, but reaping the direct child failed. Cleanup is unconfirmed."
            }
        }
    } else {
        match child.try_wait() {
            Ok(Some(_)) => {
                "The direct child had already exited and was reaped. Descendant cleanup is unconfirmed."
            }
            _ if group_killed => {
                "Group termination was requested, but direct-child termination and exit could not be confirmed. The process may still be running."
            }
            _ => {
                "Termination failed and direct-child exit could not be confirmed. The process may still be running."
            }
        }
    };
    counts.record_cleanup_detail(detail);
}

/// Like [`spawn_command`], but pipes stdin: `stdin_body` is written after spawn (pipe closed on drop).
pub fn spawn_command_with_stdin(
    cmd: &str,
    args: &[&str],
    working_dir: Option<&Path>,
    env_filter: Option<&HashMap<String, String>>,
    env_overrides: Option<&[(String, String)]>,
    os_sandbox: &dyn OsSandbox,
    stdin_body: &[u8],
) -> Result<Child, SandboxError> {
    spawn_command_observed(
        cmd,
        args,
        working_dir,
        env_filter,
        env_overrides,
        os_sandbox,
        Some(stdin_body),
        &mut "spawn",
        &OutputCounts::default(),
    )
}

pub fn prepare_command(
    cmd: &str,
    args: &[&str],
    working_dir: Option<&Path>,
    env_filter: Option<&HashMap<String, String>>,
    env_overrides: Option<&[(String, String)]>,
    os_sandbox: &dyn OsSandbox,
) -> PreparedCommand {
    let (program, full_args) = if let Some((wrapper, prefix_args)) = os_sandbox.wrap_command() {
        let mut all_args = prefix_args;
        all_args.push(cmd.to_string());
        all_args.extend(args.iter().map(|s| s.to_string()));
        (wrapper, all_args)
    } else {
        (
            cmd.to_string(),
            args.iter().map(|s| s.to_string()).collect(),
        )
    };

    let env = match (env_filter, env_overrides) {
        (None, None) => None,
        (Some(base), None) => Some(base.clone()),
        (None, Some(overrides)) => Some(overrides.iter().cloned().collect()),
        (Some(base), Some(overrides)) => {
            let mut merged = base.clone();
            for (k, v) in overrides {
                merged.insert(k.clone(), v.clone());
            }
            Some(merged)
        }
    };

    PreparedCommand {
        program,
        args: full_args,
        cwd: working_dir.map(|p| p.to_path_buf()),
        env,
    }
}

pub fn execute_in_pty(
    prepared: &PreparedCommand,
    timeout: Duration,
    check_interval: Option<Duration>,
    os_sandbox: &dyn OsSandbox,
) -> Result<ExecutionResult, SandboxError> {
    execute_in_pty_observed(
        prepared,
        timeout,
        check_interval,
        os_sandbox,
        None,
        &mut "pty_run",
        &OutputCounts::default(),
    )
}

pub(crate) fn execute_in_pty_observed(
    prepared: &PreparedCommand,
    timeout: Duration,
    check_interval: Option<Duration>,
    os_sandbox: &dyn OsSandbox,
    cancellation: Option<&AtomicBool>,
    stage: &mut &'static str,
    counts: &OutputCounts,
) -> Result<ExecutionResult, SandboxError> {
    #[cfg(unix)]
    {
        return execute_in_pty_unix(
            prepared,
            timeout,
            check_interval,
            os_sandbox,
            cancellation,
            stage,
            counts,
        );
    }

    #[cfg(windows)]
    {
        return execute_in_pty_windows(
            prepared,
            timeout,
            check_interval,
            os_sandbox,
            cancellation,
            stage,
            counts,
        );
    }

    #[allow(unreachable_code)]
    Err(SandboxError::Execution(
        "PTY execution is not implemented on this platform".to_string(),
    ))
}

#[cfg(unix)]
fn execute_in_pty_unix(
    prepared: &PreparedCommand,
    timeout: Duration,
    check_interval: Option<Duration>,
    os_sandbox: &dyn OsSandbox,
    cancellation: Option<&AtomicBool>,
    stage: &mut &'static str,
    counts: &OutputCounts,
) -> Result<ExecutionResult, SandboxError> {
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::process::CommandExt;

    *stage = "pty_open";
    let mut master_fd = -1;
    let mut slave_fd = -1;
    let openpty_result = unsafe {
        libc::openpty(
            &mut master_fd,
            &mut slave_fd,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if openpty_result != 0 {
        return Err(SandboxError::Execution(format!(
            "Failed to open PTY: {}",
            std::io::Error::last_os_error()
        )));
    }

    let master = unsafe { File::from_raw_fd(master_fd) };
    let slave = unsafe { File::from_raw_fd(slave_fd) };
    let stdin_slave = slave.try_clone().map_err(SandboxError::Io)?;
    let stdout_slave = slave.try_clone().map_err(SandboxError::Io)?;
    let stderr_slave = slave.try_clone().map_err(SandboxError::Io)?;
    let slave_fd_raw = slave.as_raw_fd();
    let master_fd_raw = master.as_raw_fd();

    let mut command = Command::new(&prepared.program);
    command.args(&prepared.args);

    if let Some(ref dir) = prepared.cwd {
        command.current_dir(dir);
    }

    if let Some(ref env) = prepared.env {
        command.env_clear();
        for (k, v) in env {
            command.env(k, v);
        }
    }

    command
        .stdin(Stdio::from(stdin_slave))
        .stdout(Stdio::from(stdout_slave))
        .stderr(Stdio::from(stderr_slave));

    unsafe {
        command.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            if libc::ioctl(slave_fd_raw, libc::TIOCSCTTY as _, 0) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            if master_fd_raw >= 0 {
                libc::close(master_fd_raw);
            }
            if slave_fd_raw > 2 {
                libc::close(slave_fd_raw);
            }
            Ok(())
        });
    }

    *stage = "sandbox_apply";
    os_sandbox.apply(&mut command)?;

    *stage = "spawn";
    let mut child = command.spawn().map_err(SandboxError::SpawnFailed)?;
    drop(slave);

    *stage = "sandbox_post_spawn";
    if let Err(error) = os_sandbox.post_spawn(&child) {
        cleanup_failed_setup(&mut child, counts);
        return Err(error);
    }

    *stage = "pty_run";
    collect_pty_output(
        prepared,
        child,
        master,
        (),
        timeout,
        check_interval,
        cancellation,
        counts,
    )
}

#[cfg(windows)]
fn execute_in_pty_windows(
    prepared: &PreparedCommand,
    timeout: Duration,
    check_interval: Option<Duration>,
    os_sandbox: &dyn OsSandbox,
    cancellation: Option<&AtomicBool>,
    stage: &mut &'static str,
    counts: &OutputCounts,
) -> Result<ExecutionResult, SandboxError> {
    use portable_pty::{CommandBuilder, PtySize, native_pty_system};

    *stage = "pty_open";
    let pty_system = native_pty_system();
    let pair = pty_system
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| SandboxError::Execution(format!("Failed to open PTY: {e}")))?;
    let reader = pair
        .master
        .try_clone_reader()
        .map_err(|e| SandboxError::Execution(format!("Failed to open PTY reader: {e}")))?;

    let mut cmd = CommandBuilder::new(&prepared.program);
    cmd.args(prepared.args.iter().map(|s| s.as_str()).collect::<Vec<_>>());
    if let Some(ref dir) = prepared.cwd {
        cmd.cwd(dir);
    }
    if let Some(ref env) = prepared.env {
        cmd.env_clear();
        for (k, v) in env {
            cmd.env(k, v);
        }
    }

    *stage = "spawn";
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| SandboxError::Execution(format!("Failed to spawn PTY command: {e}")))?;

    *stage = "sandbox_post_spawn";
    let setup = match child.as_raw_handle() {
        Some(handle) => os_sandbox.post_spawn_pty_handle(handle),
        None => Err(SandboxError::SandboxSetup(
            "PTY child handle unavailable".into(),
        )),
    };
    if let Err(error) = setup {
        let killed = child
            .process_id()
            .is_some_and(|pid| kill_process(pid).is_ok())
            || portable_pty::ChildKiller::kill(child.as_mut()).is_ok();
        counts.record_cleanup_detail(if killed {
            if portable_pty::Child::wait(child.as_mut()).is_ok() {
                "Termination was requested and the direct PTY child was reaped. Descendant cleanup is unconfirmed."
            } else {
                "Termination was requested, but reaping the PTY child failed. Cleanup is unconfirmed."
            }
        } else {
            "PTY child termination failed. Direct-child and descendant cleanup are unconfirmed."
        });
        return Err(error);
    }

    drop(pair.slave);

    *stage = "pty_run";
    collect_pty_output(
        prepared,
        child,
        reader,
        pair.master,
        timeout,
        check_interval,
        cancellation,
        counts,
    )
}

fn collect_pty_output<R, C, K>(
    prepared: &PreparedCommand,
    mut child: C,
    mut reader: R,
    keepalive: K,
    timeout: Duration,
    check_interval: Option<Duration>,
    cancellation: Option<&AtomicBool>,
    counts: &OutputCounts,
) -> Result<ExecutionResult, SandboxError>
where
    R: Read + Send + 'static,
    C: PtyChild,
{
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let stdout_count = Arc::clone(&counts.stdout);
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        let mut collected = String::new();
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    stdout_count.fetch_add(n as u64, Ordering::Release);
                    collected.push_str(&String::from_utf8_lossy(&buf[..n]));
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(strip_ansi(&collected));
    });

    let start = Instant::now();
    let deadline = start + timeout;
    let poll_interval = check_interval.unwrap_or(Duration::from_millis(50));
    let mut timed_out = false;
    let exit_code;

    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                exit_code = status;
                break;
            }
            Ok(None) => {
                if cancellation.is_some_and(|flag| flag.load(Ordering::Acquire)) {
                    cleanup_pty_child(&mut child, counts);
                    return Err(SandboxError::Cancelled);
                }
                if Instant::now() >= deadline {
                    counts.record_pty_timeout(timeout);
                    cleanup_pty_child(&mut child, counts);
                    timed_out = true;
                    exit_code = -1;
                    break;
                }
                let interval = if cancellation.is_some() {
                    poll_interval.min(Duration::from_millis(50))
                } else {
                    poll_interval
                };
                std::thread::sleep(
                    interval.min(deadline.saturating_duration_since(Instant::now())),
                );
            }
            Err(e) => {
                cleanup_pty_child(&mut child, counts);
                return Err(e);
            }
        }
    }

    // Closing the Windows pseudo-console lets the reader observe EOF.
    drop(keepalive);
    let mut stdout = rx.recv_timeout(Duration::from_secs(2)).unwrap_or_default();
    if timed_out {
        if !stdout.is_empty() {
            stdout.push('\n');
        }
        stdout.push_str("[PTY timeout]");
    }

    Ok(ExecutionResult {
        exit_code,
        stdout,
        stderr: String::new(),
        duration: start.elapsed(),
        command: prepared.program.clone(),
        args: prepared.args.clone(),
        sandbox_type: "pty".to_string(),
    })
}

fn cleanup_pty_child(child: &mut impl PtyChild, counts: &OutputCounts) {
    let group_killed = child
        .process_id()
        .is_some_and(|pid| kill_process(pid).is_ok());
    let direct_killed = child.kill().is_ok();
    let detail = if direct_killed {
        if child.wait().is_ok() {
            if group_killed {
                "Process-group termination was requested and the direct PTY child was reaped."
            } else {
                "Group termination failed. The direct PTY child was terminated and reaped. Descendant cleanup is unconfirmed."
            }
        } else {
            "Termination was requested, but reaping the PTY child failed. Cleanup is unconfirmed."
        }
    } else {
        match child.try_wait() {
            Ok(Some(_)) => {
                "The direct PTY child had already exited and was reaped. Descendant cleanup is unconfirmed."
            }
            _ => {
                "Direct PTY child termination and exit could not be confirmed. Descendant cleanup is unconfirmed."
            }
        }
    };
    counts.record_cleanup_detail(detail);
}

trait PtyChild {
    fn process_id(&self) -> Option<u32>;
    fn try_wait(&mut self) -> Result<Option<i32>, SandboxError>;
    fn kill(&mut self) -> Result<(), SandboxError>;
    fn wait(&mut self) -> Result<(), SandboxError>;
}

#[cfg(unix)]
impl PtyChild for Child {
    fn process_id(&self) -> Option<u32> {
        Some(self.id())
    }

    fn try_wait(&mut self) -> Result<Option<i32>, SandboxError> {
        self.try_wait()
            .map(|status| status.map(|s| s.code().unwrap_or(-1)))
            .map_err(SandboxError::SpawnFailed)
    }

    fn kill(&mut self) -> Result<(), SandboxError> {
        Child::kill(self).map_err(SandboxError::SpawnFailed)
    }

    fn wait(&mut self) -> Result<(), SandboxError> {
        Child::wait(self)
            .map(|_| ())
            .map_err(SandboxError::SpawnFailed)
    }
}

#[cfg(windows)]
impl PtyChild for Box<dyn portable_pty::Child + Send + Sync> {
    fn process_id(&self) -> Option<u32> {
        portable_pty::Child::process_id(self.as_ref())
    }

    fn try_wait(&mut self) -> Result<Option<i32>, SandboxError> {
        portable_pty::Child::try_wait(self.as_mut())
            .map_err(|e| SandboxError::Execution(format!("Error waiting for PTY child: {e}")))
            .map(|status| status.map(|s| s.exit_code().try_into().unwrap_or(-1)))
    }

    fn kill(&mut self) -> Result<(), SandboxError> {
        portable_pty::ChildKiller::kill(self.as_mut())
            .map_err(|e| SandboxError::Execution(format!("Failed to kill PTY child: {e}")))
    }

    fn wait(&mut self) -> Result<(), SandboxError> {
        portable_pty::Child::wait(self.as_mut())
            .map(|_| ())
            .map_err(|e| SandboxError::Execution(format!("Failed to wait for PTY child: {e}")))
    }
}

fn strip_ansi(input: &str) -> String {
    static ANSI_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = ANSI_RE.get_or_init(|| {
        regex::Regex::new(r"(\x1b\[[0-9;]*[a-zA-Z]|\x1b\][^\x07]*\x07|\x1b[()][0-9A-B]|\x1b[>=<])")
            .expect("static regex")
    });
    re.replace_all(input, "").to_string()
}

/// Wait for a child process to complete, optionally enforcing a timeout.
/// If the timeout fires the process is killed and `SandboxError::Timeout` is returned.
pub fn execute_with_timeout(
    child: Child,
    timeout: Option<Duration>,
) -> Result<ExecutionResult, SandboxError> {
    execute_with_timeout_cancellable(child, timeout, None)
}

/// Like [`execute_with_timeout`], but also terminates the child process group when the host
/// cancellation flag is set.
pub fn execute_with_timeout_cancellable(
    child: Child,
    timeout: Option<Duration>,
    cancellation: Option<Arc<AtomicBool>>,
) -> Result<ExecutionResult, SandboxError> {
    execute_with_timeout_observed(child, timeout, cancellation, Arc::default())
}

pub(crate) fn execute_with_timeout_observed(
    child: Child,
    timeout: Option<Duration>,
    cancellation: Option<Arc<AtomicBool>>,
    counts: Arc<OutputCounts>,
) -> Result<ExecutionResult, SandboxError> {
    if timeout.is_none() && cancellation.is_none() {
        let start = Instant::now();
        let output = child
            .wait_with_output()
            .map_err(SandboxError::SpawnFailed)?;
        return Ok(ExecutionResult {
            exit_code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            duration: start.elapsed(),
            command: String::new(),
            args: Vec::new(),
            sandbox_type: String::new(),
        });
    }
    execute_observed(child, timeout, None, cancellation, counts)
}

/// Read stdout/stderr from a child process in real time, forwarding to the
/// parent's stdout/stderr while also capturing the full output.
pub fn stream_output(
    child: Child,
    forward_stdout: bool,
    forward_stderr: bool,
) -> Result<ExecutionResult, SandboxError> {
    stream_output_observed(child, forward_stdout, forward_stderr, None, Arc::default())
}

pub(crate) fn stream_output_observed(
    mut child: Child,
    forward_stdout: bool,
    forward_stderr: bool,
    cancellation: Option<Arc<AtomicBool>>,
    counts: Arc<OutputCounts>,
) -> Result<ExecutionResult, SandboxError> {
    let start = Instant::now();
    let child_stdout = child.stdout.take();
    let child_stderr = child.stderr.take();
    let stdout_counts = Arc::clone(&counts);
    let stdout_handle = std::thread::spawn(move || {
        child_stdout
            .map(|out| {
                read_stream_output(out, &stdout_counts.stdout, |line| {
                    if forward_stdout {
                        println!("{line}");
                    }
                })
            })
            .transpose()
            .map(Option::unwrap_or_default)
    });
    let stderr_counts = Arc::clone(&counts);
    let stderr_handle = std::thread::spawn(move || {
        child_stderr
            .map(|err| {
                read_stream_output(err, &stderr_counts.stderr, |line| {
                    if forward_stderr {
                        eprintln!("{line}");
                    }
                })
            })
            .transpose()
            .map(Option::unwrap_or_default)
    });

    let mut status = None;
    let status = loop {
        if status.is_none() {
            match child.try_wait() {
                Ok(Some(exit)) => status = Some(exit),
                Ok(None) => {}
                Err(error) => {
                    cleanup_failed_setup(&mut child, &counts);
                    return Err(SandboxError::SpawnFailed(error));
                }
            }
        }
        if status.is_some() && stdout_handle.is_finished() && stderr_handle.is_finished() {
            break status.expect("child exit was observed");
        }
        if cancellation
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            if status.is_some() {
                record_reaped_group_cleanup(child.id(), &counts);
            } else {
                cleanup_failed_setup(&mut child, &counts);
            }
            return Err(SandboxError::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let duration = start.elapsed();
    let stdout = stdout_handle
        .join()
        .map_err(|_| std::io::Error::other("stdout reader panicked"));
    let stderr = stderr_handle
        .join()
        .map_err(|_| std::io::Error::other("stderr reader panicked"));
    let stdout = stdout.and_then(|result| result).map_err(SandboxError::Io)?;
    let stderr = stderr.and_then(|result| result).map_err(SandboxError::Io)?;

    Ok(ExecutionResult {
        exit_code: status.code().unwrap_or(-1),
        stdout,
        stderr,
        duration,
        command: String::new(),
        args: Vec::new(),
        sandbox_type: String::new(),
    })
}

fn read_stream_output(
    reader: impl Read,
    count: &AtomicU64,
    mut forward: impl FnMut(&str),
) -> std::io::Result<String> {
    let mut reader = BufReader::new(reader);
    let mut captured = String::new();
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        let size = reader.read_until(b'\n', &mut bytes)?;
        if size == 0 {
            break;
        }
        count.fetch_add(size as u64, Ordering::Release);
        let line = std::str::from_utf8(&bytes)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        let line = match line.strip_suffix('\n') {
            Some(line) => line.strip_suffix('\r').unwrap_or(line),
            None => line,
        };
        forward(line);
        captured.push_str(line);
        captured.push('\n');
    }
    Ok(captured)
}

/// Execute a child process with combined wall-clock and idle-output timeouts.
///
/// The process is killed if:
/// - `wall_timeout` elapses (total execution time), OR
/// - `idle_timeout` elapses with no new output on either stdout or stderr.
///
/// Output is captured (not forwarded) and returned in the result.
pub fn execute_with_idle_timeout(
    child: Child,
    wall_timeout: Option<Duration>,
    idle_timeout: Duration,
) -> Result<ExecutionResult, SandboxError> {
    execute_with_idle_timeout_cancellable(child, wall_timeout, idle_timeout, None)
}

/// Like [`execute_with_idle_timeout`], but cancels the child process group as soon as the host
/// cancellation flag is set.
pub fn execute_with_idle_timeout_cancellable(
    child: Child,
    wall_timeout: Option<Duration>,
    idle_timeout: Duration,
    cancellation: Option<Arc<AtomicBool>>,
) -> Result<ExecutionResult, SandboxError> {
    execute_with_idle_timeout_observed(
        child,
        wall_timeout,
        idle_timeout,
        cancellation,
        Arc::default(),
    )
}

pub(crate) fn execute_with_idle_timeout_observed(
    child: Child,
    wall_timeout: Option<Duration>,
    idle_timeout: Duration,
    cancellation: Option<Arc<AtomicBool>>,
    counts: Arc<OutputCounts>,
) -> Result<ExecutionResult, SandboxError> {
    execute_observed(
        child,
        wall_timeout,
        Some(idle_timeout),
        cancellation,
        counts,
    )
}

fn execute_observed(
    mut child: Child,
    wall_timeout: Option<Duration>,
    idle_timeout: Option<Duration>,
    cancellation: Option<Arc<AtomicBool>>,
    counts: Arc<OutputCounts>,
) -> Result<ExecutionResult, SandboxError> {
    use std::sync::mpsc;

    let start = Instant::now();
    let child_stdout = child.stdout.take();
    let child_stderr = child.stderr.take();
    let (tx, rx) = mpsc::sync_channel::<()>(1);
    let tx_out = tx.clone();
    let stdout_counts = Arc::clone(&counts);
    let stdout_handle = std::thread::spawn(move || {
        child_stdout
            .map(|out| read_observed_output(out, &stdout_counts.stdout, tx_out))
            .transpose()
            .map(Option::unwrap_or_default)
    });
    let stderr_counts = Arc::clone(&counts);
    let stderr_handle = std::thread::spawn(move || {
        child_stderr
            .map(|err| read_observed_output(err, &stderr_counts.stderr, tx))
            .transpose()
            .map(Option::unwrap_or_default)
    });

    // Retain the child until it exits and keep monitoring until both output
    // readers finish. Descendants may inherit the pipes after the child exits.
    let mut last_output = start;
    let mut status = None;
    let status = loop {
        if status.is_none() {
            match child.try_wait() {
                Ok(Some(exit)) => status = Some(exit),
                Ok(None) => {}
                Err(error) => {
                    cleanup_failed_setup(&mut child, &counts);
                    return Err(SandboxError::SpawnFailed(error));
                }
            }
        }
        if status.is_some() && stdout_handle.is_finished() && stderr_handle.is_finished() {
            break status.expect("child exit was observed");
        }
        let interruption = if cancellation
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Acquire))
        {
            Some(SandboxError::Cancelled)
        } else if let Some(wall) = wall_timeout.filter(|wall| start.elapsed() >= *wall) {
            Some(SandboxError::Timeout(wall))
        } else if let Some(idle) = idle_timeout.filter(|idle| last_output.elapsed() >= *idle) {
            Some(SandboxError::IdleTimeout(idle))
        } else {
            None
        };
        if let Some(error) = interruption {
            if status.is_some() {
                record_reaped_group_cleanup(child.id(), &counts);
            } else {
                cleanup_failed_setup(&mut child, &counts);
            }
            // Readers may remain blocked on pipes inherited by descendants.
            // Dropping their handles avoids delaying the deadline indefinitely.
            return Err(error);
        }
        match rx.recv_timeout(Duration::from_millis(25)) {
            Ok(()) => last_output = Instant::now(),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                std::thread::sleep(Duration::from_millis(25));
            }
        }
    };

    let duration = start.elapsed();
    let stdout = stdout_handle
        .join()
        .map_err(|_| std::io::Error::other("stdout reader panicked"))
        .and_then(|result| result)
        .map_err(SandboxError::Io)?;
    let stderr = stderr_handle
        .join()
        .map_err(|_| std::io::Error::other("stderr reader panicked"))
        .and_then(|result| result)
        .map_err(SandboxError::Io)?;

    Ok(ExecutionResult {
        exit_code: status.code().unwrap_or(-1),
        stdout,
        stderr,
        duration,
        command: String::new(),
        args: Vec::new(),
        sandbox_type: String::new(),
    })
}

fn record_reaped_group_cleanup(pid: u32, counts: &OutputCounts) {
    let detail = if kill_process(pid).is_ok() {
        "The direct child was reaped and process-group termination was requested. Descendant and output-reader completion are unconfirmed."
    } else {
        "The direct child was reaped, but process-group termination failed. Descendant and output-reader completion are unconfirmed."
    };
    counts.record_cleanup_detail(detail);
}

fn read_observed_output(
    mut reader: impl Read,
    count: &AtomicU64,
    activity: std::sync::mpsc::SyncSender<()>,
) -> std::io::Result<String> {
    let mut captured = Vec::new();
    let mut buffer = [0u8; 4096];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(size) => {
                count.fetch_add(size as u64, Ordering::Release);
                captured.extend_from_slice(&buffer[..size]);
                let _ = activity.try_send(());
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(String::from_utf8_lossy(&captured).into_owned())
}

fn kill_process(pid: u32) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let result = unsafe {
            // Children are placed in their own session/process group before
            // exec. A negative PID targets that whole group, preventing a
            // timed-out shell or tool from leaving grandchildren behind.
            libc::kill(-(pid as i32), libc::SIGKILL)
        };
        if result == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(windows)]
    {
        // `/T` terminates descendants as well as the direct child, matching the Unix process
        // group cleanup above. `taskkill` is present on supported Windows versions and avoids
        // making the portable sandbox depend on an additional Win32 bindings crate.
        let status = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other("process tree termination failed"))
        }
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        let _ = pid;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "process group termination unavailable",
        ))
    }
}

/// Put each non-PTY child in its own process group so timeout cleanup can
/// terminate its complete descendant tree.
fn configure_process_group(command: &mut Command) -> Result<(), SandboxError> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        unsafe {
            command.pre_exec(|| {
                if libc::setpgid(0, 0) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    #[cfg(not(unix))]
    {
        let _ = command;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executor::sandbox_noop::NoopSandbox;

    #[cfg(unix)]
    #[test]
    fn failed_setup_reaps_child_and_reports_primary_error() {
        use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};
        use std::sync::atomic::AtomicU32;

        struct SetupSandbox {
            pid: AtomicU32,
            fail: bool,
        }
        impl OsSandbox for SetupSandbox {
            fn apply(&self, _: &mut Command) -> Result<(), SandboxError> {
                Ok(())
            }
            fn name(&self) -> &str {
                "test"
            }
            fn post_spawn(&self, child: &Child) -> Result<(), SandboxError> {
                self.pid.store(child.id(), Ordering::Release);
                if self.fail {
                    Err(SandboxError::SandboxSetup("PRIVATE setup detail".into()))
                } else {
                    Ok(())
                }
            }
        }
        #[derive(Default)]
        struct Capture(Mutex<Vec<(String, String, String)>>);
        impl EventHook for Capture {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                if event.descriptor.code.as_str() == "product_os.model_sandbox.execution.failed" {
                    let mut row = (String::new(), String::new(), String::new());
                    for field in event.fields {
                        match (field.key, field.value) {
                            ("reason", FieldValue::Code(value)) => row.0 = value.into(),
                            ("stage", FieldValue::Code(value)) => row.1 = value.into(),
                            ("explanation", FieldValue::Explanation(value)) => {
                                row.2 = value.as_str().into()
                            }
                            _ => {}
                        }
                    }
                    self.0.lock().unwrap().push(row);
                }
                Ok(())
            }
        }
        for fail_post_spawn in [true, false] {
            let sandbox = SetupSandbox {
                pid: AtomicU32::new(0),
                fail: fail_post_spawn,
            };
            let capture = Arc::new(Capture::default());
            let input = vec![b'x'; 1024 * 1024];
            let result = crate::process_diagnostics::observe_with_output(
                &LogTrace::from_arc(capture.clone()),
                "stdin",
                |stage, counts| {
                    spawn_command_observed(
                        "/bin/sh",
                        &["-c", "exec 0<&-; exec /bin/sleep 30"],
                        None,
                        None,
                        None,
                        &sandbox,
                        Some(&input),
                        stage,
                        counts,
                    )
                },
            );
            if fail_post_spawn {
                assert!(matches!(result, Err(SandboxError::SandboxSetup(_))));
            } else {
                assert!(
                    matches!(result, Err(SandboxError::Io(ref e)) if e.kind() == std::io::ErrorKind::BrokenPipe)
                );
            }
            let pid = sandbox.pid.load(Ordering::Acquire) as i32;
            assert!(pid > 0);
            let wait = unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
            let error = std::io::Error::last_os_error();
            if wait == 0 {
                let _ = kill_process(pid as u32);
                unsafe {
                    libc::waitpid(pid, std::ptr::null_mut(), 0);
                }
            }
            assert_eq!(wait, -1);
            assert_eq!(error.raw_os_error(), Some(libc::ECHILD));
            let records = capture.0.lock().unwrap();
            assert_eq!(records.len(), 1);
            assert_eq!(
                records[0].0,
                if fail_post_spawn {
                    "sandbox_post_spawn_failed"
                } else {
                    "stdin_write_failed"
                }
            );
            assert_eq!(
                records[0].1,
                if fail_post_spawn {
                    "sandbox_post_spawn"
                } else {
                    "stdin_write"
                }
            );
            assert!(records[0].2.contains("reaped"));
            assert!(!records[0].2.contains("PRIVATE"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn timeout_reports_direct_cleanup_when_group_is_unavailable() {
        // This child deliberately has no separate process group.
        let child = Command::new("/bin/sleep")
            .arg("30")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        let counts = Arc::new(OutputCounts::default());
        let result = execute_with_timeout_observed(
            child,
            Some(Duration::from_millis(50)),
            None,
            Arc::clone(&counts),
        );
        assert!(matches!(result, Err(SandboxError::Timeout(_))));
        assert!(
            counts
                .cleanup_detail()
                .unwrap()
                .contains("Descendant cleanup is unconfirmed")
        );
        assert_eq!(
            unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) },
            -1
        );
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
    }

    #[cfg(unix)]
    #[test]
    fn wall_timeout_covers_pipes_inherited_after_child_exit() {
        let child = spawn_command(
            "/bin/sh",
            &["-c", "sleep 30 & exit 0"],
            None,
            None,
            None,
            &NoopSandbox,
        )
        .unwrap();
        let counts = Arc::new(OutputCounts::default());
        let started = Instant::now();
        let result = execute_with_timeout_observed(
            child,
            Some(Duration::from_millis(100)),
            None,
            Arc::clone(&counts),
        );
        assert!(matches!(result, Err(SandboxError::Timeout(_))));
        assert!(started.elapsed() < Duration::from_secs(3));
        assert!(
            counts
                .cleanup_detail()
                .unwrap()
                .contains("direct child was reaped")
        );
    }

    #[cfg(unix)]
    #[test]
    fn pty_timeout_reports_cleanup_without_changing_return_result() {
        use product_os_log_trace::{EmitError, Event, EventHook, FieldValue, LogTrace};

        #[derive(Default)]
        struct Capture(Mutex<Vec<(String, u64, String)>>);
        impl EventHook for Capture {
            fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
                event.validate().unwrap();
                let mut row = (String::new(), 0, String::new());
                for field in event.fields {
                    match (field.key, field.value) {
                        ("reason", FieldValue::Code(value)) => row.0 = value.into(),
                        ("stdout_bytes", FieldValue::Count(value)) => row.1 = value,
                        ("explanation", FieldValue::Explanation(value)) => {
                            row.2 = value.as_str().into()
                        }
                        _ => {}
                    }
                }
                self.0.lock().unwrap().push(row);
                Ok(())
            }
        }
        let capture = Arc::new(Capture::default());
        let prepared = PreparedCommand {
            program: "/bin/sh".into(),
            args: vec![
                "-c".into(),
                "printf PRIVATE_OUTPUT; exec /bin/sleep 30".into(),
            ],
            cwd: None,
            env: None,
        };
        let result = crate::process_diagnostics::observe_with_output(
            &LogTrace::from_arc(capture.clone()),
            "pty",
            |stage, counts| {
                execute_in_pty_observed(
                    &prepared,
                    Duration::from_millis(150),
                    Some(Duration::from_millis(10)),
                    &NoopSandbox,
                    None,
                    stage,
                    counts,
                )
            },
        )
        .unwrap();
        assert_eq!(result.exit_code, -1);
        assert!(result.stdout.contains("[PTY timeout]"));
        let events = capture.0.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].0, "pty_timeout");
        assert!(events[0].1 > 0);
        assert!(events[0].2.contains("reaped"));
        assert!(!events[0].2.contains("PRIVATE_OUTPUT"));
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_cleans_streaming_and_pty_children() {
        let cancellation = Arc::new(AtomicBool::new(true));
        let counts = Arc::new(OutputCounts::default());
        let child = spawn_command("/bin/sleep", &["30"], None, None, None, &NoopSandbox).unwrap();
        let pid = child.id() as i32;
        let result = stream_output_observed(
            child,
            false,
            false,
            Some(Arc::clone(&cancellation)),
            Arc::clone(&counts),
        );
        assert!(matches!(result, Err(SandboxError::Cancelled)));
        assert!(counts.cleanup_detail().unwrap().contains("reaped"));
        assert_eq!(
            unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) },
            -1
        );

        let prepared = PreparedCommand {
            program: "/bin/sleep".into(),
            args: vec!["30".into()],
            cwd: None,
            env: None,
        };
        let counts = OutputCounts::default();
        let result = execute_in_pty_observed(
            &prepared,
            Duration::from_secs(30),
            None,
            &NoopSandbox,
            Some(&cancellation),
            &mut "pty_run",
            &counts,
        );
        assert!(matches!(result, Err(SandboxError::Cancelled)));
        assert!(counts.cleanup_detail().unwrap().contains("reaped"));
    }

    #[test]
    fn streaming_reader_reports_invalid_data_and_counts_observed_bytes() {
        let count = AtomicU64::new(0);
        let mut lines = Vec::new();
        let error = read_stream_output(std::io::Cursor::new(b"hello\r\n\xff\n"), &count, |line| {
            lines.push(line.to_string())
        })
        .unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(count.load(Ordering::Acquire), 9);
        assert_eq!(lines, ["hello"]);
    }

    #[test]
    fn observed_reader_preserves_bytes_and_reports_io_failure() {
        struct FailsAfterData(bool);
        impl Read for FailsAfterData {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                if self.0 {
                    return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
                }
                self.0 = true;
                buffer[..3].copy_from_slice(b"abc");
                Ok(3)
            }
        }
        let count = AtomicU64::new(0);
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let error = read_observed_output(FailsAfterData(false), &count, sender).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe);
        assert_eq!(count.load(Ordering::Acquire), 3);
        assert!(receiver.try_recv().is_ok());
    }

    #[test]
    fn spawn_echo_hello() {
        let child = spawn_command("echo", &["hello"], None, None, None, &NoopSandbox).unwrap();
        let result = execute_with_timeout(child, None).unwrap();
        assert_eq!(result.exit_code, 0);
        assert!(result.stdout.trim().contains("hello"));
    }

    #[test]
    fn spawn_false_returns_nonzero() {
        let child = spawn_command("false", &[], None, None, None, &NoopSandbox).unwrap();
        let result = execute_with_timeout(child, None).unwrap();
        assert_ne!(result.exit_code, 0);
    }

    #[test]
    fn timeout_kills_long_running_process() {
        let child = spawn_command("sleep", &["60"], None, None, None, &NoopSandbox).unwrap();
        let result = execute_with_timeout(child, Some(Duration::from_millis(100)));
        assert!(
            matches!(result, Err(SandboxError::Timeout(_))),
            "expected Timeout error, got {result:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_kills_a_running_process_group() {
        let child =
            spawn_command("sh", &["-c", "sleep 30"], None, None, None, &NoopSandbox).unwrap();
        let cancellation = Arc::new(AtomicBool::new(false));
        let signal = Arc::clone(&cancellation);
        let notifier = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            signal.store(true, Ordering::Release);
        });
        let started = Instant::now();
        let result = execute_with_timeout_cancellable(child, None, Some(cancellation));
        notifier.join().unwrap();

        assert!(
            matches!(result, Err(SandboxError::Cancelled)),
            "got {result:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[cfg(unix)]
    #[test]
    fn idle_monitor_enforces_wall_timeout_during_continuous_output() {
        let child = spawn_command(
            "sh",
            &["-c", "while :; do printf x; sleep 0.01; done"],
            None,
            None,
            None,
            &NoopSandbox,
        )
        .unwrap();
        let result = execute_with_idle_timeout(
            child,
            Some(Duration::from_millis(100)),
            Duration::from_secs(5),
        );
        assert!(
            matches!(result, Err(SandboxError::Timeout(_))),
            "expected wall timeout while output was active, got {result:?}"
        );
    }

    #[test]
    fn no_timeout_completes_normally() {
        let child = spawn_command("echo", &["ok"], None, None, None, &NoopSandbox).unwrap();
        let result = execute_with_timeout(child, Some(Duration::from_secs(10))).unwrap();
        assert_eq!(result.exit_code, 0);
        assert!(result.stdout.trim().contains("ok"));
    }

    #[test]
    fn stream_output_captures() {
        let child = spawn_command("echo", &["streamed"], None, None, None, &NoopSandbox).unwrap();
        let result = stream_output(child, false, false).unwrap();
        assert_eq!(result.exit_code, 0);
        assert!(result.stdout.trim().contains("streamed"));
    }

    #[test]
    fn spawn_nonexistent_command_fails() {
        let result = spawn_command(
            "__nonexistent_command_xyz__",
            &[],
            None,
            None,
            None,
            &NoopSandbox,
        );
        assert!(
            matches!(result, Err(SandboxError::SpawnFailed(_))),
            "expected SpawnFailed, got {result:?}"
        );
    }

    #[test]
    fn stderr_captured() {
        // `ls` on a nonexistent path writes to stderr
        let child = spawn_command(
            "ls",
            &["/nonexistent_path_xyz"],
            None,
            None,
            None,
            &NoopSandbox,
        )
        .unwrap();
        let result = execute_with_timeout(child, None).unwrap();
        assert_ne!(result.exit_code, 0);
        assert!(!result.stderr.is_empty());
    }

    #[test]
    fn env_filter_restricts_environment() {
        let mut env = HashMap::new();
        env.insert("MY_VAR".to_string(), "hello".to_string());

        let child = spawn_command("env", &[], None, Some(&env), None, &NoopSandbox).unwrap();
        let result = execute_with_timeout(child, None).unwrap();
        assert!(result.stdout.contains("MY_VAR=hello"));
        // PATH should not be present since we used env_clear + selective add
        assert!(!result.stdout.contains("HOME="));
    }
}
