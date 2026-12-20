//! PID file management for the daemon process.
//!
//! Provides functions for writing, reading, and checking PID files to prevent
//! multiple daemon instances from running simultaneously and to detect stale
//! daemon processes that crashed without cleanup.

use std::path::Path;

use crate::error::{DaemonError, Result};

/// Write the current process PID to a file.
///
/// Creates parent directories if they don't exist. Overwrites any existing
/// PID file at the given path.
pub async fn write_pid_file(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let pid = std::process::id();
    // A PID alone is not a durable process identity: a container restart often
    // gives the new daemon PID 1 again. Persist the Linux process start time
    // too, so a PID reused after a reboot is recognised as stale rather than
    // preventing the daemon from recovering.
    let contents = match process_start_marker(pid) {
        Some(marker) => format!("{pid}\n{marker}\n"),
        None => pid.to_string(),
    };
    tokio::fs::write(path, contents).await?;
    tracing::debug!("Wrote PID {} to {:?}", pid, path);
    Ok(())
}

/// Read the PID from a PID file.
///
/// Returns `Ok(None)` if the file does not exist.
/// Returns an error if the file exists but cannot be parsed.
pub async fn read_pid_file(path: &Path) -> Result<Option<u32>> {
    Ok(read_pid_record(path).await?.map(|record| record.pid))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PidRecord {
    pid: u32,
    /// Linux `/proc/<pid>/stat` start-time ticks when available.
    start_marker: Option<String>,
}

async fn read_pid_record(path: &Path) -> Result<Option<PidRecord>> {
    let contents = match tokio::fs::read_to_string(path).await {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut lines = contents.lines();
    let pid = lines
        .next()
        .unwrap_or_default()
        .trim()
        .parse::<u32>()
        .map_err(|e| DaemonError::Internal(format!("Invalid PID in {:?}: {}", path, e)))?;
    let start_marker = lines
        .next()
        .map(str::trim)
        .filter(|marker| !marker.is_empty())
        .map(ToOwned::to_owned);
    Ok(Some(PidRecord { pid, start_marker }))
}

/// Return a process incarnation marker on Linux.
///
/// Field 22 of `/proc/<pid>/stat` is the number of clock ticks since boot at
/// process start. It changes when a PID is reused, including across container
/// restarts where PID 1 is reused inside a durable volume.
#[cfg(target_os = "linux")]
fn process_start_marker(pid: u32) -> Option<String> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after_comm = stat.rsplit_once(") ")?.1;
    after_comm.split_whitespace().nth(19).map(ToOwned::to_owned)
}

#[cfg(not(target_os = "linux"))]
fn process_start_marker(_pid: u32) -> Option<String> {
    None
}

/// Check if a process with the given PID is currently running.
///
/// Uses `kill(pid, 0)` which checks for the existence of a process without
/// actually sending a signal. Returns `true` if the process exists.
#[cfg(unix)]
pub fn is_process_running(pid: u32) -> bool {
    process_exists_from_kill_result(libc_kill(pid as i32, 0), last_errno())
}

/// On non-Unix platforms, always return false (unsupported).
#[cfg(not(unix))]
pub fn is_process_running(_pid: u32) -> bool {
    false
}

/// Thin wrapper around the kill(2) syscall.
///
/// We avoid pulling in the `libc` or `nix` crate for a single function.
/// On macOS/Linux this is available as a standard POSIX function.
#[cfg(unix)]
fn libc_kill(pid: i32, sig: i32) -> i32 {
    // SAFETY: kill(2) with signal 0 is safe — it only checks process existence.
    unsafe {
        extern "C" {
            fn kill(pid: i32, sig: i32) -> i32;
        }
        kill(pid, sig)
    }
}

#[cfg(unix)]
fn last_errno() -> Option<i32> {
    std::io::Error::last_os_error().raw_os_error()
}

#[cfg(unix)]
fn process_exists_from_kill_result(result: i32, errno: Option<i32>) -> bool {
    const ESRCH: i32 = 3;

    if result == 0 {
        return true;
    }

    // `kill(pid, 0)` returning EPERM means the process exists but we lack
    // permission to signal it. Only ESRCH is definite non-existence.
    !matches!(errno, Some(ESRCH))
}

/// Remove the PID file.
///
/// Silently succeeds if the file does not exist.
pub async fn remove_pid_file(path: &Path) -> Result<()> {
    match tokio::fs::remove_file(path).await {
        Ok(()) => {
            tracing::debug!("Removed PID file {:?}", path);
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Already gone — nothing to do.
        }
        Err(e) => return Err(e.into()),
    }
    Ok(())
}

/// Check if a PID file exists but the referenced process is dead (stale).
///
/// Returns:
/// - `Ok(true)` if the PID file exists and the process is NOT running (stale).
/// - `Ok(false)` if the PID file does not exist, or the process IS running.
/// - `Err(...)` if the PID file exists but can't be parsed.
pub async fn check_stale_pid(path: &Path) -> Result<bool> {
    match read_pid_record(path).await? {
        None => Ok(false),
        Some(record) => {
            if !is_process_running(record.pid) {
                tracing::info!(
                    "Stale PID file detected at {:?} (PID {} is not running)",
                    path,
                    record.pid
                );
                return Ok(true);
            }

            if let Some(expected_marker) = record.start_marker {
                let actual_marker = process_start_marker(record.pid);
                if actual_marker.as_deref() != Some(expected_marker.as_str()) {
                    tracing::info!(
                        "Stale PID file detected at {:?} (PID {} was reused)",
                        path,
                        record.pid
                    );
                    return Ok(true);
                }
            } else if legacy_pid_may_be_from_a_previous_container(record.pid) {
                // Legacy PID-only files cannot distinguish a previous
                // container's PID 1 from this freshly started process.
                return Ok(true);
            }

            Ok(false)
        }
    }
}

#[cfg(target_os = "linux")]
fn legacy_pid_may_be_from_a_previous_container(pid: u32) -> bool {
    pid == std::process::id()
}

#[cfg(not(target_os = "linux"))]
fn legacy_pid_may_be_from_a_previous_container(_pid: u32) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_write_and_read_pid() {
        let dir = tempfile::tempdir().unwrap();
        let pid_path = dir.path().join("test.pid");

        write_pid_file(&pid_path).await.unwrap();

        let pid = read_pid_file(&pid_path).await.unwrap();
        assert!(pid.is_some());
        assert_eq!(pid.unwrap(), std::process::id());
    }

    #[tokio::test]
    async fn test_read_nonexistent_pid() {
        let dir = tempfile::tempdir().unwrap();
        let pid_path = dir.path().join("nonexistent.pid");

        let pid = read_pid_file(&pid_path).await.unwrap();
        assert!(pid.is_none());
    }

    #[tokio::test]
    async fn test_remove_pid_file() {
        let dir = tempfile::tempdir().unwrap();
        let pid_path = dir.path().join("test.pid");

        write_pid_file(&pid_path).await.unwrap();
        assert!(pid_path.exists());

        remove_pid_file(&pid_path).await.unwrap();
        assert!(!pid_path.exists());
    }

    #[tokio::test]
    async fn test_remove_nonexistent_pid() {
        let dir = tempfile::tempdir().unwrap();
        let pid_path = dir.path().join("nonexistent.pid");

        // Should not error
        remove_pid_file(&pid_path).await.unwrap();
    }

    #[test]
    fn test_is_process_running() {
        // Current process should be running
        assert!(is_process_running(std::process::id()));
        // PID 0 may or may not succeed depending on OS permissions;
        // use a very high PID that's unlikely to exist
        assert!(!is_process_running(4_000_000));
    }

    #[cfg(unix)]
    #[test]
    fn test_process_exists_from_kill_result_treats_eperm_as_running() {
        assert!(process_exists_from_kill_result(-1, Some(1)));
        assert!(!process_exists_from_kill_result(-1, Some(3)));
    }

    #[tokio::test]
    async fn test_check_stale_pid_no_file() {
        let dir = tempfile::tempdir().unwrap();
        let pid_path = dir.path().join("nonexistent.pid");
        assert!(!check_stale_pid(&pid_path).await.unwrap());
    }

    #[tokio::test]
    async fn test_check_stale_pid_live_process() {
        let dir = tempfile::tempdir().unwrap();
        let pid_path = dir.path().join("test.pid");

        // Write our own PID — we are alive
        write_pid_file(&pid_path).await.unwrap();
        assert!(!check_stale_pid(&pid_path).await.unwrap());
    }

    #[tokio::test]
    async fn test_check_stale_pid_dead_process() {
        let dir = tempfile::tempdir().unwrap();
        let pid_path = dir.path().join("test.pid");

        // Write a PID that doesn't exist
        tokio::fs::write(&pid_path, "4000000").await.unwrap();
        assert!(check_stale_pid(&pid_path).await.unwrap());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn test_check_stale_pid_detects_reused_pid_marker() {
        let dir = tempfile::tempdir().unwrap();
        let pid_path = dir.path().join("test.pid");
        tokio::fs::write(
            &pid_path,
            format!("{}\nnot-the-current-process\n", std::process::id()),
        )
        .await
        .unwrap();

        assert!(check_stale_pid(&pid_path).await.unwrap());
    }
}
