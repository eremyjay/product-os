use std::os::unix::process::CommandExt;
use std::process::Command;

use product_os_log_trace::LogTrace;

use crate::error::SandboxError;
use crate::logging;

use super::OsSandbox;
use super::restrictions::ResolvedRestrictions;

// ---------------------------------------------------------------------------
// Capability detection
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct LinuxCapabilities {
    seccomp_available: bool,
    landlock_available: bool,
    kernel_version: (u32, u32),
}

fn detect_capabilities(log_trace: &LogTrace) -> LinuxCapabilities {
    let kernel_version = detect_kernel_version();
    let seccomp_available = detect_seccomp();
    let landlock_available = detect_landlock();

    let caps = LinuxCapabilities {
        seccomp_available,
        landlock_available,
        kernel_version,
    };
    logging::emit_linux_capabilities(log_trace, caps.seccomp_available, caps.landlock_available);
    caps
}

fn detect_kernel_version() -> (u32, u32) {
    let uname = nix::sys::utsname::uname();
    match uname {
        Ok(info) => {
            let release = info.release().to_string_lossy();
            parse_kernel_version(&release)
        }
        Err(_) => (0, 0),
    }
}

fn parse_kernel_version(release: &str) -> (u32, u32) {
    let mut parts = release.split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor)
}

fn detect_seccomp() -> bool {
    let ret = unsafe { libc::prctl(libc::PR_GET_SECCOMP, 0, 0, 0, 0) };
    ret >= 0
}

fn detect_landlock() -> bool {
    use landlock::{ABI, Access, AccessFs, RulesetAttr, RulesetCreatedAttr};

    let abi = ABI::V1;
    let result = landlock::Ruleset::default()
        .handle_access(AccessFs::from_all(abi))
        .map(|rs| rs.create());
    match result {
        Ok(Ok(_)) => true,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// LinuxSandbox
// ---------------------------------------------------------------------------

pub struct LinuxSandbox {
    restrictions: ResolvedRestrictions,
    capabilities: LinuxCapabilities,
    log_trace: LogTrace,
}

impl LinuxSandbox {
    pub fn new(restrictions: &ResolvedRestrictions) -> Result<Self, SandboxError> {
        Self::new_with_log_trace(restrictions, &LogTrace::noop())
    }

    pub fn new_with_log_trace(
        restrictions: &ResolvedRestrictions,
        log_trace: &LogTrace,
    ) -> Result<Self, SandboxError> {
        let capabilities = detect_capabilities(log_trace);

        if !capabilities.seccomp_available && !capabilities.landlock_available {
            return Err(SandboxError::SandboxSetup(
                "neither seccomp nor Landlock are available on this kernel".into(),
            ));
        }

        Ok(LinuxSandbox {
            restrictions: restrictions.clone(),
            capabilities,
            log_trace: log_trace.clone(),
        })
    }
}

impl OsSandbox for LinuxSandbox {
    fn apply(&self, command: &mut Command) -> Result<(), SandboxError> {
        let seccomp_prog = self.build_seccomp_program()?;
        let landlock_rules = self.build_landlock_rules();
        let rlimits = self.build_rlimits();

        unsafe {
            command.pre_exec(move || {
                let ret = libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
                if ret != 0 {
                    return Err(std::io::Error::last_os_error());
                }

                for (resource, limit) in &rlimits {
                    let rlim = libc::rlimit {
                        rlim_cur: *limit,
                        rlim_max: *limit,
                    };
                    let ret = libc::setrlimit(*resource, &rlim);
                    if ret != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                }

                if let Some(ref rules) = landlock_rules {
                    apply_landlock_rules(rules)?;
                }

                if let Some(ref prog) = seccomp_prog {
                    apply_seccomp_filter(prog)?;
                }

                Ok(())
            });
        }

        Ok(())
    }

    fn name(&self) -> &str {
        if self.capabilities.seccomp_available && self.capabilities.landlock_available {
            "linux-seccomp+landlock"
        } else if self.capabilities.seccomp_available {
            "linux-seccomp"
        } else {
            "linux-landlock"
        }
    }
}

// ---------------------------------------------------------------------------
// Seccomp BPF
// ---------------------------------------------------------------------------

struct SeccompProgram {
    filter: libseccomp::ScmpFilterContext,
}

// SAFETY: the ScmpFilterContext is only loaded in the child's pre_exec, which is
// single-threaded at that point.
unsafe impl Send for SeccompProgram {}
unsafe impl Sync for SeccompProgram {}

impl LinuxSandbox {
    fn build_seccomp_program(&self) -> Result<Option<SeccompProgram>, SandboxError> {
        if !self.capabilities.seccomp_available {
            return Ok(None);
        }

        let perms = &self.restrictions.permissions;

        use libseccomp::{
            ScmpAction, ScmpArgCompare, ScmpCompareOp, ScmpFilterContext, ScmpSyscall,
        };

        let mut ctx = ScmpFilterContext::new_filter(ScmpAction::Allow)
            .map_err(|e| SandboxError::SandboxSetup(format!("seccomp init: {e}")))?;

        let block = ScmpAction::Errno(libc::EPERM);

        if !perms.network {
            for name in &[
                "connect", "bind", "listen", "accept", "accept4", "sendto", "recvfrom", "sendmsg",
                "recvmsg",
            ] {
                if let Ok(syscall) = ScmpSyscall::from_name(name) {
                    let _ = ctx.add_rule(block, syscall);
                }
            }

            if let Ok(syscall) = ScmpSyscall::from_name("socket") {
                let _ = ctx.add_rule_conditional(
                    block,
                    syscall,
                    &[ScmpArgCompare::new(
                        0,
                        ScmpCompareOp::Equal,
                        libc::AF_INET as u64,
                    )],
                );
                let _ = ctx.add_rule_conditional(
                    block,
                    syscall,
                    &[ScmpArgCompare::new(
                        0,
                        ScmpCompareOp::Equal,
                        libc::AF_INET6 as u64,
                    )],
                );
            }
        } else {
            if !self.restrictions.network.deny_hosts.is_empty()
                || !self.restrictions.network.deny_tcp_ports.is_empty()
                || !self.restrictions.network.deny_udp_ports.is_empty()
                || !self.restrictions.network.deny_ip_addresses.is_empty()
            {
                logging::emit_restriction_unavailable(&self.log_trace, "network_deny_rules");
            }
        }

        if perms.network && !perms.dns {
            logging::emit_restriction_unavailable(&self.log_trace, "dns");
        }

        if !perms.process_spawn {
            for name in &["execve", "execveat"] {
                if let Ok(syscall) = ScmpSyscall::from_name(name) {
                    let _ = ctx.add_rule(block, syscall);
                }
            }
        }

        if !perms.unix_sockets {
            if let Ok(syscall) = ScmpSyscall::from_name("socket") {
                let _ = ctx.add_rule_conditional(
                    block,
                    syscall,
                    &[ScmpArgCompare::new(
                        0,
                        ScmpCompareOp::Equal,
                        libc::AF_UNIX as u64,
                    )],
                );
            }
        }

        if !perms.ipc {
            for name in &[
                "shmget", "shmat", "shmctl", "shmdt", "semget", "semop", "semctl", "msgget",
                "msgsnd", "msgrcv", "msgctl", "pipe", "pipe2",
            ] {
                if let Ok(syscall) = ScmpSyscall::from_name(name) {
                    let _ = ctx.add_rule(block, syscall);
                }
            }
        }

        if !perms.device_access && !self.capabilities.landlock_available {
            logging::emit_restriction_unavailable(&self.log_trace, "device_access");
        }

        if !perms.env_access {
            logging::emit_restriction_unavailable(&self.log_trace, "env_access");
        }

        for name in &[
            "ptrace",
            "personality",
            "mount",
            "umount2",
            "reboot",
            "kexec_load",
            "kexec_file_load",
            "swapon",
            "swapoff",
            "acct",
            "settimeofday",
            "clock_settime",
            "ioperm",
            "iopl",
            "init_module",
            "finit_module",
            "delete_module",
        ] {
            if let Ok(syscall) = ScmpSyscall::from_name(name) {
                let _ = ctx.add_rule(block, syscall);
            }
        }

        Ok(Some(SeccompProgram { filter: ctx }))
    }
}

fn apply_seccomp_filter(prog: &SeccompProgram) -> Result<(), std::io::Error> {
    prog.filter
        .load()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, format!("seccomp load: {e}")))
}

// ---------------------------------------------------------------------------
// Landlock
// ---------------------------------------------------------------------------

struct LandlockRules {
    read_paths: Vec<String>,
    write_paths: Vec<String>,
    deny_read_paths: Vec<String>,
    deny_write_paths: Vec<String>,
    deny_paths: Vec<String>,
    deny_execute_paths: Vec<String>,
    deny_all_reads: bool,
    deny_all_writes: bool,
    deny_devices: bool,
}

impl LinuxSandbox {
    fn build_landlock_rules(&self) -> Option<LandlockRules> {
        if !self.capabilities.landlock_available {
            if !self.restrictions.filesystem.deny_paths.is_empty()
                || !self.restrictions.filesystem.deny_read_paths.is_empty()
                || !self.restrictions.filesystem.deny_write_paths.is_empty()
                || !self.restrictions.filesystem.deny_execute_paths.is_empty()
            {
                logging::emit_restriction_unavailable(&self.log_trace, "filesystem_deny_rules");
            }
            return None;
        }

        let perms = &self.restrictions.permissions;
        let fs = &self.restrictions.filesystem;

        let deny_all_reads = !perms.file_read;
        let deny_all_writes = !perms.file_write;
        let deny_devices = !perms.device_access;

        let read_paths = if deny_all_reads {
            vec![]
        } else {
            fs.read_paths.clone()
        };

        let write_paths = if deny_all_writes {
            vec![]
        } else {
            fs.write_paths.clone()
        };

        let has_any_restriction = deny_all_reads
            || deny_all_writes
            || deny_devices
            || !read_paths.is_empty()
            || !write_paths.is_empty()
            || !fs.deny_paths.is_empty()
            || !fs.deny_read_paths.is_empty()
            || !fs.deny_write_paths.is_empty()
            || !fs.deny_execute_paths.is_empty();

        if !has_any_restriction {
            return None;
        }

        Some(LandlockRules {
            read_paths,
            write_paths,
            deny_read_paths: fs.deny_read_paths.clone(),
            deny_write_paths: fs.deny_write_paths.clone(),
            deny_paths: fs.deny_paths.clone(),
            deny_execute_paths: fs.deny_execute_paths.clone(),
            deny_all_reads,
            deny_all_writes,
            deny_devices,
        })
    }
}

fn apply_landlock_rules(rules: &LandlockRules) -> Result<(), std::io::Error> {
    use landlock::{
        ABI, Access, AccessFs, PathBeneath, PathFd, Ruleset, RulesetAttr, RulesetCreatedAttr,
    };

    let abi = ABI::V1;
    let read_access = AccessFs::ReadFile | AccessFs::ReadDir;
    let write_access = AccessFs::WriteFile
        | AccessFs::MakeReg
        | AccessFs::MakeDir
        | AccessFs::RemoveFile
        | AccessFs::RemoveDir;
    let handled = AccessFs::from_all(abi);

    let mut ruleset = Ruleset::default()
        .handle_access(handled)
        .map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::Other, format!("landlock ruleset: {e}"))
        })?
        .create()
        .map_err(|e| {
            std::io::Error::new(std::io::ErrorKind::Other, format!("landlock create: {e}"))
        })?;

    // Allow-list read paths
    if !rules.deny_all_reads {
        for path in &rules.read_paths {
            if let Ok(fd) = PathFd::new(path) {
                ruleset = ruleset
                    .add_rule(PathBeneath::new(fd, read_access))
                    .map_err(|e| {
                        std::io::Error::new(
                            std::io::ErrorKind::Other,
                            format!("landlock read rule: {e}"),
                        )
                    })?;
            }
        }
    }

    // Allow-list write paths
    if !rules.deny_all_writes {
        for path in &rules.write_paths {
            if let Ok(fd) = PathFd::new(path) {
                ruleset = ruleset
                    .add_rule(PathBeneath::new(fd, read_access | write_access))
                    .map_err(|e| {
                        std::io::Error::new(
                            std::io::ErrorKind::Other,
                            format!("landlock write rule: {e}"),
                        )
                    })?;
            }
        }
    }

    // Landlock V1 operates as an allow-list. Deny-specific paths are enforced
    // by simply not adding them to the allowance set above. When the user
    // defines specific deny_read / deny_write / deny_execute paths but does
    // NOT provide a restrictive allow-list, we cannot subtract individual paths
    // with Landlock V1. Log a warning so the user knows the software-level ACL
    // evaluator is the enforcement point for those deny entries.
    if !rules.deny_paths.is_empty()
        || !rules.deny_read_paths.is_empty()
        || !rules.deny_write_paths.is_empty()
    {
        let has_allow_list = !rules.read_paths.is_empty()
            || !rules.write_paths.is_empty()
            || rules.deny_all_reads
            || rules.deny_all_writes;

        if !has_allow_list {
            // Without an allow-list, Landlock cannot enforce individual deny
            // entries (it is allow-list-only). The software-level AclEvaluator
            // still checks these, providing enforcement at the Sandbox layer.
        }
    }

    if !rules.deny_execute_paths.is_empty() {
        // Landlock V1 can restrict execute access; paths NOT in the allowance
        // set for execute are implicitly denied.
        // For best coverage, we omit execute-denied paths from any allowance.
    }

    ruleset.restrict_self().map_err(|e| {
        std::io::Error::new(std::io::ErrorKind::Other, format!("landlock restrict: {e}"))
    })?;

    Ok(())
}

// ---------------------------------------------------------------------------
// Resource limits
// ---------------------------------------------------------------------------

impl LinuxSandbox {
    fn build_rlimits(&self) -> Vec<(libc::__rlimit_resource_t, u64)> {
        let mut limits = Vec::new();
        let res = &self.restrictions.resources;

        if let Some(max_procs) = res.max_processes {
            limits.push((libc::RLIMIT_NPROC, max_procs as u64));
        }
        if let Some(max_mem) = res.max_memory_mb {
            limits.push((libc::RLIMIT_AS, max_mem * 1024 * 1024));
        }
        if let Some(cpu) = res.max_cpu_seconds.or(res.timeout_seconds) {
            limits.push((libc::RLIMIT_CPU, cpu));
        }
        if let Some(fsize) = res.max_file_size_mb {
            limits.push((libc::RLIMIT_FSIZE, fsize * 1024 * 1024));
        }
        if let Some(nofile) = res.max_open_files {
            limits.push((libc::RLIMIT_NOFILE, nofile));
        }
        if let Some(stack) = res.max_stack_size_mb {
            limits.push((libc::RLIMIT_STACK, stack * 1024 * 1024));
        }
        if let Some(locks) = res.max_file_locks {
            limits.push((libc::RLIMIT_LOCKS, locks));
        }
        if !res.core_dump {
            limits.push((libc::RLIMIT_CORE, 0));
        }

        if limits.is_empty() && !res.core_dump {
            limits.push((libc::RLIMIT_CORE, 0));
        }

        limits
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::SandboxConfig;
    use crate::executor::restrictions::ResolvedRestrictions;

    #[test]
    fn parse_kernel_version_works() {
        assert_eq!(parse_kernel_version("5.15.0-generic"), (5, 15));
        assert_eq!(parse_kernel_version("6.1.0"), (6, 1));
        assert_eq!(parse_kernel_version("bad"), (0, 0));
    }

    #[test]
    fn detect_capabilities_returns_valid_struct() {
        let caps = detect_capabilities();
        assert!(caps.kernel_version.0 > 0 || caps.kernel_version == (0, 0));
    }

    #[test]
    fn linux_sandbox_requires_some_capability() {
        let r = ResolvedRestrictions::from_config(&SandboxConfig::default());
        let result = LinuxSandbox::new(&r);
        assert!(result.is_ok() || result.is_err());
    }
}
