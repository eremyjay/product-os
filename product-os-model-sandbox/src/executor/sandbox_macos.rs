use std::os::unix::process::CommandExt;
use std::process::Command;

use product_os_log_trace::LogTrace;

use crate::error::SandboxError;
use crate::logging;

use super::OsSandbox;
use super::restrictions::{ResolvedRestrictions, resolve_path_targets};

/// macOS sandbox using Apple's Seatbelt / `sandbox-exec`.
///
/// A Seatbelt profile string is generated from [`ResolvedRestrictions`] at
/// construction time.  At execution time the command is rewritten so that it
/// runs under `sandbox-exec -p <profile>`.
pub struct MacOsSandbox {
    restrictions: ResolvedRestrictions,
    profile: String,
    log_trace: LogTrace,
}

impl MacOsSandbox {
    pub fn new(restrictions: &ResolvedRestrictions) -> Result<Self, SandboxError> {
        Self::new_with_log_trace(restrictions, &LogTrace::noop())
    }

    pub fn new_with_log_trace(
        restrictions: &ResolvedRestrictions,
        log_trace: &LogTrace,
    ) -> Result<Self, SandboxError> {
        let profile = generate_seatbelt_profile(restrictions);
        if !restrictions.permissions.env_access {
            logging::emit_restriction_unavailable(log_trace, "env_access");
        }

        Ok(MacOsSandbox {
            restrictions: restrictions.clone(),
            profile,
            log_trace: log_trace.clone(),
        })
    }
}

impl OsSandbox for MacOsSandbox {
    fn apply(&self, command: &mut Command) -> Result<(), SandboxError> {
        let rlimits = self.build_rlimits();

        if !rlimits.is_empty() {
            unsafe {
                command.pre_exec(move || {
                    for &(resource, limit) in &rlimits {
                        let rlim = libc::rlimit {
                            rlim_cur: limit,
                            rlim_max: limit,
                        };
                        let ret = libc::setrlimit(resource, &rlim);
                        if ret != 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                    }
                    Ok(())
                });
            }
        }

        Ok(())
    }

    fn name(&self) -> &str {
        "macos-seatbelt"
    }

    fn wrap_command(&self) -> Option<(String, Vec<String>)> {
        Some((
            "sandbox-exec".to_string(),
            vec!["-p".to_string(), self.profile.clone()],
        ))
    }
}

// ---------------------------------------------------------------------------
// Resource limits (POSIX rlimits)
// ---------------------------------------------------------------------------

impl MacOsSandbox {
    fn build_rlimits(&self) -> Vec<(libc::c_int, u64)> {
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
        if res.max_file_locks.is_some() {
            logging::emit_restriction_unavailable(&self.log_trace, "max_file_locks");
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
// Seatbelt profile generation
// ---------------------------------------------------------------------------

fn generate_seatbelt_profile(r: &ResolvedRestrictions) -> String {
    let perms = &r.permissions;
    let mut lines: Vec<String> = Vec::new();

    lines.push("(version 1)".into());
    lines.push("(allow default)".into());

    // -- Permission-based blanket denials --

    if !perms.file_read {
        lines.push("(deny file-read*)".into());
    }

    if !perms.file_write {
        lines.push("(deny file-write*)".into());
    }

    if !perms.process_spawn {
        lines.push("(deny process-exec*)".into());
    }

    if !perms.device_access {
        emit_deny_path(&mut lines, "/dev");
    }

    if !perms.ipc {
        lines.push("(deny ipc-posix-shm*)".into());
        lines.push("(deny ipc-posix-sem*)".into());
        lines.push("(deny ipc-sysv-shm*)".into());
        lines.push("(deny ipc-sysv-sem*)".into());
        lines.push("(deny ipc-sysv-msg*)".into());
        lines.push("(deny mach-lookup (global-name \"com.apple.pasteboard.pboard\"))".into());
    }

    if !perms.unix_sockets {
        lines.push("(deny network-outbound (local unix))".into());
        lines.push("(deny network-inbound (local unix))".into());
    }

    // -- Network --

    if !perms.network {
        lines.push("(deny network*)".into());

        for host in &r.network.allow_hosts {
            lines.push(format!("(allow network* (remote tcp \"{host}:*\"))"));
        }
    } else {
        if !perms.dns {
            lines.push("(deny network* (remote udp \"*:53\"))".into());
            lines.push("(deny network* (remote tcp \"*:53\"))".into());
        }

        for host in &r.network.deny_hosts {
            lines.push(format!("(deny network* (remote tcp \"{host}:*\"))"));
        }

        for range in &r.network.deny_tcp_ports {
            emit_deny_port_rules(&mut lines, range, "tcp");
        }

        for range in &r.network.deny_udp_ports {
            emit_deny_port_rules(&mut lines, range, "udp");
        }
    }

    // -- Filesystem deny paths --

    for path in &r.filesystem.deny_paths {
        emit_deny_path(&mut lines, path);
    }

    for path in &r.filesystem.deny_read_paths {
        emit_deny_read_path(&mut lines, path);
    }

    for path in &r.filesystem.deny_write_paths {
        emit_deny_write_path(&mut lines, path);
    }

    for path in &r.filesystem.deny_execute_paths {
        for t in resolve_path_targets(path) {
            lines.push(format!(
                "(deny process-exec (literal \"{t}\") (subpath \"{t}\"))"
            ));
        }
    }

    lines.join("\n") + "\n"
}

fn emit_deny_port_rules(lines: &mut Vec<String>, range: &crate::acl::port::PortRange, proto: &str) {
    match range {
        crate::acl::port::PortRange::Single(p) => {
            lines.push(format!("(deny network* (remote {proto} \"*:{p}\"))"));
        }
        crate::acl::port::PortRange::Range { from, to } => {
            for p in *from..=*to {
                lines.push(format!("(deny network* (remote {proto} \"*:{p}\"))"));
            }
        }
    }
}

fn emit_deny_path(lines: &mut Vec<String>, path: &str) {
    for t in resolve_path_targets(path) {
        lines.push(format!(
            "(deny file-read* (literal \"{t}\") (subpath \"{t}\"))"
        ));
        lines.push(format!(
            "(deny file-write* (literal \"{t}\") (subpath \"{t}\"))"
        ));
    }
}

fn emit_deny_read_path(lines: &mut Vec<String>, path: &str) {
    for t in resolve_path_targets(path) {
        lines.push(format!(
            "(deny file-read* (literal \"{t}\") (subpath \"{t}\"))"
        ));
    }
}

fn emit_deny_write_path(lines: &mut Vec<String>, path: &str) {
    for t in resolve_path_targets(path) {
        lines.push(format!(
            "(deny file-write* (literal \"{t}\") (subpath \"{t}\"))"
        ));
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{
        FilesystemConfig, NetworkConfig, PermissionsConfig, ResourceConfig, SandboxConfig,
        SandboxSettings,
    };
    use crate::executor::restrictions::ResolvedRestrictions;

    fn test_restrictions() -> ResolvedRestrictions {
        let config = SandboxConfig {
            sandbox: Some(SandboxSettings {
                name: Some("test".into()),
                os_sandbox: Some(true),
                ..Default::default()
            }),
            filesystem: Some(FilesystemConfig {
                read: Some(vec!["/home/user/project".into()]),
                write: Some(vec!["/tmp".into()]),
                deny: Some(vec!["/etc/shadow".into()]),
                ..Default::default()
            }),
            network: Some(NetworkConfig {
                allow: Some(false),
                allow_hosts: Some(vec!["api.github.com".into()]),
                ..Default::default()
            }),
            resources: Some(ResourceConfig {
                max_processes: Some(10),
                max_memory_mb: Some(512),
                timeout_seconds: Some(300),
                ..Default::default()
            }),
            ..Default::default()
        };
        ResolvedRestrictions::from_config(&config)
    }

    #[test]
    fn profile_contains_version_and_allow_default() {
        let profile = generate_seatbelt_profile(&test_restrictions());
        assert!(profile.contains("(version 1)"));
        assert!(profile.contains("(allow default)"));
    }

    #[test]
    fn profile_denies_filesystem_paths() {
        let profile = generate_seatbelt_profile(&test_restrictions());
        assert!(
            profile
                .contains("(deny file-read* (literal \"/etc/shadow\") (subpath \"/etc/shadow\"))"),
            "profile missing deny for /etc/shadow: {profile}"
        );
        assert!(
            profile
                .contains("(deny file-write* (literal \"/etc/shadow\") (subpath \"/etc/shadow\"))"),
            "profile missing write-deny for /etc/shadow: {profile}"
        );
    }

    #[test]
    fn profile_denies_network_with_host_exception() {
        let profile = generate_seatbelt_profile(&test_restrictions());
        assert!(profile.contains("(deny network*)"));
        assert!(profile.contains("(allow network* (remote tcp \"api.github.com:*\"))"));
    }

    #[test]
    fn profile_allows_network_when_enabled() {
        let config = SandboxConfig {
            network: Some(NetworkConfig {
                allow: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = ResolvedRestrictions::from_config(&config);
        let profile = generate_seatbelt_profile(&r);
        assert!(!profile.contains("(deny network*)"));
    }

    #[test]
    fn profile_no_network_deny_when_config_absent() {
        let r = ResolvedRestrictions::from_config(&SandboxConfig::default());
        let profile = generate_seatbelt_profile(&r);
        assert!(!profile.contains("(deny network*)"));
    }

    #[test]
    fn wrap_command_returns_sandbox_exec() {
        let sandbox = MacOsSandbox::new(&test_restrictions()).unwrap();
        let (program, args) = sandbox.wrap_command().unwrap();
        assert_eq!(program, "sandbox-exec");
        assert_eq!(args[0], "-p");
        assert!(args[1].contains("(version 1)"));
    }

    #[test]
    fn name_is_macos_seatbelt() {
        let sandbox = MacOsSandbox::new(&test_restrictions()).unwrap();
        assert_eq!(sandbox.name(), "macos-seatbelt");
    }

    #[test]
    fn sandbox_exec_blocks_denied_path() {
        let config = SandboxConfig {
            sandbox: Some(SandboxSettings {
                os_sandbox: Some(true),
                ..Default::default()
            }),
            filesystem: Some(FilesystemConfig {
                deny: Some(vec!["/etc".into()]),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = ResolvedRestrictions::from_config(&config);
        let sandbox = MacOsSandbox::new(&r).unwrap();

        let (program, mut prefix) = sandbox.wrap_command().unwrap();
        prefix.push("cat".into());
        prefix.push("/etc/hosts".into());

        let output = match Command::new(&program).args(&prefix).output() {
            Ok(o) => o,
            Err(e) => {
                eprintln!("skipping sandbox_exec test (sandbox-exec unavailable): {e}");
                return;
            }
        };

        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("sandbox_apply") {
            eprintln!("skipping: sandbox-exec cannot apply profile in this context");
            return;
        }

        assert_ne!(
            output.status.code().unwrap_or(-1),
            0,
            "expected non-zero exit when reading denied path"
        );
    }

    #[test]
    fn sandbox_exec_allows_permitted_read() {
        let r = ResolvedRestrictions::from_config(&SandboxConfig::default());
        let sandbox = MacOsSandbox::new(&r).unwrap();

        let tmp = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(tmp.path(), "hello sandbox").unwrap();

        let (program, mut prefix) = sandbox.wrap_command().unwrap();
        prefix.push("cat".into());
        prefix.push(tmp.path().to_string_lossy().into_owned());

        let output = match Command::new(&program).args(&prefix).output() {
            Ok(o) => o,
            Err(e) => {
                eprintln!("skipping sandbox_exec test (sandbox-exec unavailable): {e}");
                return;
            }
        };

        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("sandbox_apply") {
            eprintln!("skipping: sandbox-exec cannot apply profile in this context");
            return;
        }

        assert_eq!(
            output.status.code().unwrap_or(-1),
            0,
            "expected success reading allowed path; stderr = {}",
            stderr,
        );
    }

    // -- Permission-based profile tests --

    #[test]
    fn profile_denies_file_write_when_permission_false() {
        let config = SandboxConfig {
            permissions: Some(PermissionsConfig {
                file_write: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = ResolvedRestrictions::from_config(&config);
        let profile = generate_seatbelt_profile(&r);
        assert!(profile.contains("(deny file-write*)"));
        assert!(!profile.contains("(deny file-read*)"));
    }

    #[test]
    fn profile_denies_file_read_when_permission_false() {
        let config = SandboxConfig {
            permissions: Some(PermissionsConfig {
                file_read: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = ResolvedRestrictions::from_config(&config);
        let profile = generate_seatbelt_profile(&r);
        assert!(profile.contains("(deny file-read*)"));
    }

    #[test]
    fn profile_denies_process_exec_when_permission_false() {
        let config = SandboxConfig {
            permissions: Some(PermissionsConfig {
                process_spawn: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = ResolvedRestrictions::from_config(&config);
        let profile = generate_seatbelt_profile(&r);
        assert!(profile.contains("(deny process-exec*)"));
    }

    #[test]
    fn profile_denies_ipc_when_permission_false() {
        let config = SandboxConfig {
            permissions: Some(PermissionsConfig {
                ipc: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = ResolvedRestrictions::from_config(&config);
        let profile = generate_seatbelt_profile(&r);
        assert!(profile.contains("(deny ipc-posix-shm*)"));
        assert!(profile.contains("(deny ipc-sysv-msg*)"));
    }

    #[test]
    fn profile_denies_unix_sockets_when_permission_false() {
        let config = SandboxConfig {
            permissions: Some(PermissionsConfig {
                unix_sockets: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = ResolvedRestrictions::from_config(&config);
        let profile = generate_seatbelt_profile(&r);
        assert!(profile.contains("(deny network-outbound (local unix))"));
        assert!(profile.contains("(deny network-inbound (local unix))"));
    }

    #[test]
    fn profile_denies_network_when_permission_false() {
        let config = SandboxConfig {
            permissions: Some(PermissionsConfig {
                network: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = ResolvedRestrictions::from_config(&config);
        let profile = generate_seatbelt_profile(&r);
        assert!(profile.contains("(deny network*)"));
    }

    #[test]
    fn profile_denies_dns_when_network_allowed() {
        let config = SandboxConfig {
            permissions: Some(PermissionsConfig {
                network: Some(true),
                dns: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = ResolvedRestrictions::from_config(&config);
        let profile = generate_seatbelt_profile(&r);
        assert!(
            !profile.contains("(deny network*)"),
            "blanket network deny should not appear"
        );
        assert!(profile.contains("(deny network* (remote udp \"*:53\"))"));
        assert!(profile.contains("(deny network* (remote tcp \"*:53\"))"));
    }

    #[test]
    fn profile_denies_device_access_when_permission_false() {
        let config = SandboxConfig {
            permissions: Some(PermissionsConfig {
                device_access: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = ResolvedRestrictions::from_config(&config);
        let profile = generate_seatbelt_profile(&r);
        assert!(profile.contains("(deny file-read* (literal \"/dev\") (subpath \"/dev\"))"));
        assert!(profile.contains("(deny file-write* (literal \"/dev\") (subpath \"/dev\"))"));
    }

    #[test]
    fn profile_no_permission_denials_when_all_default() {
        let r = ResolvedRestrictions::from_config(&SandboxConfig::default());
        let profile = generate_seatbelt_profile(&r);
        assert!(!profile.contains("(deny file-write*)"));
        assert!(!profile.contains("(deny file-read*)"));
        assert!(!profile.contains("(deny process-exec*)"));
        assert!(!profile.contains("(deny network*)"));
        assert!(!profile.contains("(deny ipc-"));
    }
}
