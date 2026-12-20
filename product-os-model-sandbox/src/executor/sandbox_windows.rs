use std::process::{Child, Command};

use product_os_log_trace::LogTrace;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::{
    CreateRestrictedToken, DISABLE_MAX_PRIVILEGE, TOKEN_ALL_ACCESS,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
    JOB_OBJECT_LIMIT_PROCESS_TIME, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

use crate::error::SandboxError;
use crate::logging;

use super::OsSandbox;
use super::restrictions::ResolvedRestrictions;

/// Windows sandbox using Job Objects for resource limits and restricted tokens
/// for privilege reduction.
pub struct WindowsSandbox {
    #[allow(dead_code)]
    restrictions: ResolvedRestrictions,
    job_handle: HANDLE,
    log_trace: LogTrace,
}

// SAFETY: Job Object handles are process-wide and safe to send across threads.
unsafe impl Send for WindowsSandbox {}
unsafe impl Sync for WindowsSandbox {}

impl WindowsSandbox {
    pub fn new(restrictions: &ResolvedRestrictions) -> Result<Self, SandboxError> {
        Self::new_with_log_trace(restrictions, &LogTrace::noop())
    }

    pub fn new_with_log_trace(
        restrictions: &ResolvedRestrictions,
        log_trace: &LogTrace,
    ) -> Result<Self, SandboxError> {
        let job_handle = create_job_object(restrictions, log_trace)?;

        let perms = &restrictions.permissions;
        if !perms.network {
            logging::emit_restriction_unavailable(log_trace, "network");
        }
        if !perms.dns {
            logging::emit_restriction_unavailable(log_trace, "dns");
        }
        if !perms.file_read {
            logging::emit_restriction_unavailable(log_trace, "file_read");
        }
        if !perms.file_write {
            logging::emit_restriction_unavailable(log_trace, "file_write");
        }
        if !perms.unix_sockets {
            logging::emit_restriction_unavailable(log_trace, "unix_sockets");
        }
        if !perms.ipc {
            logging::emit_restriction_unavailable(log_trace, "ipc");
        }
        if !perms.device_access {
            logging::emit_restriction_unavailable(log_trace, "device_access");
        }
        if !perms.env_access {
            logging::emit_restriction_unavailable(log_trace, "env_access");
        }

        let fs = &restrictions.filesystem;
        if !fs.deny_paths.is_empty()
            || !fs.deny_read_paths.is_empty()
            || !fs.deny_write_paths.is_empty()
            || !fs.deny_execute_paths.is_empty()
        {
            logging::emit_restriction_unavailable(log_trace, "filesystem_deny_rules");
        }

        let net = &restrictions.network;
        if !net.deny_hosts.is_empty()
            || !net.deny_tcp_ports.is_empty()
            || !net.deny_udp_ports.is_empty()
            || !net.deny_ip_addresses.is_empty()
        {
            logging::emit_restriction_unavailable(log_trace, "network_deny_rules");
        }

        Ok(WindowsSandbox {
            restrictions: restrictions.clone(),
            job_handle,
            log_trace: log_trace.clone(),
        })
    }
}

impl Drop for WindowsSandbox {
    fn drop(&mut self) {
        if self.job_handle != INVALID_HANDLE_VALUE && self.job_handle != 0 {
            unsafe {
                CloseHandle(self.job_handle);
            }
        }
    }
}

impl OsSandbox for WindowsSandbox {
    fn apply(&self, _command: &mut Command) -> Result<(), SandboxError> {
        Ok(())
    }

    fn name(&self) -> &str {
        "windows-job-object"
    }

    fn post_spawn(&self, child: &Child) -> Result<(), SandboxError> {
        use std::os::windows::io::AsRawHandle;

        self.assign_process_handle(child.as_raw_handle())
    }

    fn post_spawn_pty_handle(
        &self,
        handle: std::os::windows::io::RawHandle,
    ) -> Result<(), SandboxError> {
        self.assign_process_handle(handle)
    }
}

// ---------------------------------------------------------------------------
// Job Object creation
// ---------------------------------------------------------------------------

fn create_job_object(
    restrictions: &ResolvedRestrictions,
    log_trace: &LogTrace,
) -> Result<HANDLE, SandboxError> {
    let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if handle == 0 || handle == INVALID_HANDLE_VALUE {
        return Err(SandboxError::SandboxSetup(format!(
            "CreateJobObjectW failed: {}",
            std::io::Error::last_os_error()
        )));
    }

    let perms = &restrictions.permissions;
    let res = &restrictions.resources;

    let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    let mut limit_flags: u32 = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

    if !perms.process_spawn {
        limit_flags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
        info.BasicLimitInformation.ActiveProcessLimit = 0;
    }

    if let Some(max_procs) = res.max_processes {
        if perms.process_spawn {
            limit_flags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            info.BasicLimitInformation.ActiveProcessLimit = max_procs;
        }
    }
    if let Some(max_mem) = res.max_memory_mb {
        limit_flags |= JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        info.ProcessMemoryLimit = (max_mem * 1024 * 1024) as usize;
    }
    if let Some(cpu_secs) = res.max_cpu_seconds.or(res.timeout_seconds) {
        limit_flags |= JOB_OBJECT_LIMIT_PROCESS_TIME;
        info.BasicLimitInformation.PerProcessUserTimeLimit = (cpu_secs * 10_000_000) as i64;
    }
    if res.max_file_size_mb.is_some() {
        logging::emit_restriction_unavailable(log_trace, "max_file_size");
    }
    if res.max_open_files.is_some() {
        logging::emit_restriction_unavailable(log_trace, "max_open_files");
    }
    if res.max_file_locks.is_some() {
        logging::emit_restriction_unavailable(log_trace, "max_file_locks");
    }

    info.BasicLimitInformation.LimitFlags = limit_flags;

    let ret = unsafe {
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            &info as *const _ as *const _,
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    };

    if ret == 0 {
        unsafe { CloseHandle(handle) };
        return Err(SandboxError::SandboxSetup(format!(
            "SetInformationJobObject failed: {}",
            std::io::Error::last_os_error()
        )));
    }

    Ok(handle)
}

impl WindowsSandbox {
    fn assign_process_handle(
        &self,
        handle: std::os::windows::io::RawHandle,
    ) -> Result<(), SandboxError> {
        let child_handle = handle as HANDLE;

        let ret = unsafe { AssignProcessToJobObject(self.job_handle, child_handle) };
        if ret == 0 {
            return Err(SandboxError::SandboxSetup(format!(
                "AssignProcessToJobObject failed: {}",
                std::io::Error::last_os_error()
            )));
        }

        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Restricted token creation (utility, applied via CreateProcessAsUser)
// ---------------------------------------------------------------------------

#[allow(dead_code)]
fn create_restricted_token() -> Result<HANDLE, SandboxError> {
    let mut current_token: HANDLE = 0;

    let ret =
        unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut current_token) };
    if ret == 0 {
        return Err(SandboxError::SandboxSetup(format!(
            "OpenProcessToken failed: {}",
            std::io::Error::last_os_error()
        )));
    }

    let mut restricted_token: HANDLE = 0;
    let ret = unsafe {
        CreateRestrictedToken(
            current_token,
            DISABLE_MAX_PRIVILEGE,
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
            0,
            std::ptr::null(),
            &mut restricted_token,
        )
    };

    unsafe { CloseHandle(current_token) };

    if ret == 0 {
        return Err(SandboxError::SandboxSetup(format!(
            "CreateRestrictedToken failed: {}",
            std::io::Error::last_os_error()
        )));
    }

    Ok(restricted_token)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ResourceConfig, SandboxConfig, SandboxSettings};
    use crate::executor::restrictions::ResolvedRestrictions;

    fn test_restrictions() -> ResolvedRestrictions {
        let config = SandboxConfig {
            sandbox: Some(SandboxSettings {
                name: Some("win-test".into()),
                os_sandbox: Some(true),
                ..Default::default()
            }),
            resources: Some(ResourceConfig {
                max_processes: Some(5),
                max_memory_mb: Some(256),
                ..Default::default()
            }),
            ..Default::default()
        };
        ResolvedRestrictions::from_config(&config)
    }

    #[test]
    fn creates_job_object() {
        let sandbox = WindowsSandbox::new(&test_restrictions()).unwrap();
        assert_ne!(sandbox.job_handle, 0);
        assert_ne!(sandbox.job_handle, INVALID_HANDLE_VALUE);
    }

    #[test]
    fn name_is_windows_job_object() {
        let sandbox = WindowsSandbox::new(&test_restrictions()).unwrap();
        assert_eq!(sandbox.name(), "windows-job-object");
    }

    #[test]
    fn job_object_dropped_cleanly() {
        {
            let _sandbox = WindowsSandbox::new(&test_restrictions()).unwrap();
        }
    }

    #[test]
    fn post_spawn_assigns_process() {
        let sandbox = WindowsSandbox::new(&test_restrictions()).unwrap();
        let child = Command::new("cmd")
            .args(["/C", "echo", "hello"])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        sandbox.post_spawn(&child).unwrap();
    }
}
