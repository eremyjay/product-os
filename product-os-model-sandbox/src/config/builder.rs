use crate::acl::AccessControlList;
use crate::acl::port::PortAcl;
use crate::config::acl_paths::AclPathsConfig;
use crate::config::environment::EnvironmentConfig;
use crate::error::{Result, SandboxError};
use crate::state::AuditConfig;
use crate::workspace::session::SessionDirConfig;

use super::{
    ConfigFormat, DenyAction, FilesystemConfig, NetworkConfig, PermissionsConfig, PolicyConfig,
    ResourceConfig, RuleConfig, SandboxConfig, SandboxSettings,
};

pub struct SandboxConfigBuilder {
    inner: SandboxConfig,
}

impl SandboxConfigBuilder {
    pub fn new() -> Self {
        Self {
            inner: SandboxConfig::default(),
        }
    }

    /// Start from a fully-permissive baseline: default policy `"allow"` and
    /// every permission toggle set to `true`.  Chainable — call further
    /// builder methods to selectively restrict (e.g. `.deny("rm", &[])`).
    pub fn test_mode(self) -> Self {
        self.default_policy("allow")
            .allow_network(true)
            .allow_dns(true)
            .allow_file_read(true)
            .allow_file_write(true)
            .allow_process_spawn(true)
            .allow_unix_sockets(true)
            .allow_ipc(true)
            .allow_device_access(true)
            .allow_env_access(true)
    }

    pub fn default_policy(mut self, policy: &str) -> Self {
        self.inner
            .policy
            .get_or_insert_with(PolicyConfig::default)
            .default = Some(policy.to_string());
        self
    }

    pub fn allow(mut self, command: &str, args: &[&str]) -> Self {
        let policy = self.inner.policy.get_or_insert_with(PolicyConfig::default);
        policy
            .allow
            .get_or_insert_with(Vec::new)
            .push(make_rule(command, args));
        self
    }

    pub fn deny(mut self, command: &str, args: &[&str]) -> Self {
        let policy = self.inner.policy.get_or_insert_with(PolicyConfig::default);
        policy
            .deny
            .get_or_insert_with(Vec::new)
            .push(make_rule(command, args));
        self
    }

    pub fn prompt(mut self, command: &str, args: &[&str]) -> Self {
        let policy = self.inner.policy.get_or_insert_with(PolicyConfig::default);
        policy
            .prompt
            .get_or_insert_with(Vec::new)
            .push(make_rule(command, args));
        self
    }

    pub fn filesystem_read(mut self, paths: &[&str]) -> Self {
        self.inner
            .filesystem
            .get_or_insert_with(FilesystemConfig::default)
            .read = Some(paths.iter().map(|s| s.to_string()).collect());
        self
    }

    pub fn filesystem_write(mut self, paths: &[&str]) -> Self {
        self.inner
            .filesystem
            .get_or_insert_with(FilesystemConfig::default)
            .write = Some(paths.iter().map(|s| s.to_string()).collect());
        self
    }

    pub fn enable_os_sandbox(mut self, enabled: bool) -> Self {
        self.inner
            .sandbox
            .get_or_insert_with(SandboxSettings::default)
            .os_sandbox = Some(enabled);
        self
    }

    pub fn timeout(mut self, seconds: u64) -> Self {
        self.inner
            .resources
            .get_or_insert_with(ResourceConfig::default)
            .timeout_seconds = Some(seconds);
        self
    }

    pub fn max_processes(mut self, n: u32) -> Self {
        self.inner
            .resources
            .get_or_insert_with(ResourceConfig::default)
            .max_processes = Some(n);
        self
    }

    pub fn max_memory_mb(mut self, mb: u64) -> Self {
        self.inner
            .resources
            .get_or_insert_with(ResourceConfig::default)
            .max_memory_mb = Some(mb);
        self
    }

    pub fn max_cpu_seconds(mut self, secs: u64) -> Self {
        self.inner
            .resources
            .get_or_insert_with(ResourceConfig::default)
            .max_cpu_seconds = Some(secs);
        self
    }

    pub fn max_file_size_mb(mut self, mb: u64) -> Self {
        self.inner
            .resources
            .get_or_insert_with(ResourceConfig::default)
            .max_file_size_mb = Some(mb);
        self
    }

    pub fn max_open_files(mut self, n: u64) -> Self {
        self.inner
            .resources
            .get_or_insert_with(ResourceConfig::default)
            .max_open_files = Some(n);
        self
    }

    pub fn max_stack_size_mb(mut self, mb: u64) -> Self {
        self.inner
            .resources
            .get_or_insert_with(ResourceConfig::default)
            .max_stack_size_mb = Some(mb);
        self
    }

    pub fn max_file_locks(mut self, n: u64) -> Self {
        self.inner
            .resources
            .get_or_insert_with(ResourceConfig::default)
            .max_file_locks = Some(n);
        self
    }

    pub fn core_dump(mut self, allow: bool) -> Self {
        self.inner
            .resources
            .get_or_insert_with(ResourceConfig::default)
            .core_dump = Some(allow);
        self
    }

    pub fn idle_timeout(mut self, secs: u64) -> Self {
        self.inner
            .resources
            .get_or_insert_with(ResourceConfig::default)
            .idle_timeout_seconds = Some(secs);
        self
    }

    pub fn network_allow(mut self, allow: bool) -> Self {
        self.inner
            .network
            .get_or_insert_with(NetworkConfig::default)
            .allow = Some(allow);
        self
    }

    pub fn network_hosts(mut self, acl: AccessControlList) -> Self {
        self.inner
            .network
            .get_or_insert_with(NetworkConfig::default)
            .hosts = Some(acl);
        self
    }

    pub fn network_ip_addresses(mut self, acl: AccessControlList) -> Self {
        self.inner
            .network
            .get_or_insert_with(NetworkConfig::default)
            .ip_addresses = Some(acl);
        self
    }

    pub fn network_tcp_ports(mut self, acl: PortAcl) -> Self {
        self.inner
            .network
            .get_or_insert_with(NetworkConfig::default)
            .tcp_ports = Some(acl);
        self
    }

    pub fn network_udp_ports(mut self, acl: PortAcl) -> Self {
        self.inner
            .network
            .get_or_insert_with(NetworkConfig::default)
            .udp_ports = Some(acl);
        self
    }

    pub fn network_urls(mut self, acl: AccessControlList) -> Self {
        self.inner
            .network
            .get_or_insert_with(NetworkConfig::default)
            .urls = Some(acl);
        self
    }

    pub fn network_allow_hosts(mut self, hosts: &[&str]) -> Self {
        self.inner
            .network
            .get_or_insert_with(NetworkConfig::default)
            .allow_hosts = Some(hosts.iter().map(|s| s.to_string()).collect());
        self
    }

    // -- permission toggles --

    pub fn allow_network(mut self, allow: bool) -> Self {
        self.inner
            .permissions
            .get_or_insert_with(PermissionsConfig::default)
            .network = Some(allow);
        self
    }

    pub fn allow_dns(mut self, allow: bool) -> Self {
        self.inner
            .permissions
            .get_or_insert_with(PermissionsConfig::default)
            .dns = Some(allow);
        self
    }

    pub fn allow_file_read(mut self, allow: bool) -> Self {
        self.inner
            .permissions
            .get_or_insert_with(PermissionsConfig::default)
            .file_read = Some(allow);
        self
    }

    pub fn allow_file_write(mut self, allow: bool) -> Self {
        self.inner
            .permissions
            .get_or_insert_with(PermissionsConfig::default)
            .file_write = Some(allow);
        self
    }

    pub fn allow_process_spawn(mut self, allow: bool) -> Self {
        self.inner
            .permissions
            .get_or_insert_with(PermissionsConfig::default)
            .process_spawn = Some(allow);
        self
    }

    pub fn allow_unix_sockets(mut self, allow: bool) -> Self {
        self.inner
            .permissions
            .get_or_insert_with(PermissionsConfig::default)
            .unix_sockets = Some(allow);
        self
    }

    pub fn allow_ipc(mut self, allow: bool) -> Self {
        self.inner
            .permissions
            .get_or_insert_with(PermissionsConfig::default)
            .ipc = Some(allow);
        self
    }

    pub fn allow_device_access(mut self, allow: bool) -> Self {
        self.inner
            .permissions
            .get_or_insert_with(PermissionsConfig::default)
            .device_access = Some(allow);
        self
    }

    pub fn allow_env_access(mut self, allow: bool) -> Self {
        self.inner
            .permissions
            .get_or_insert_with(PermissionsConfig::default)
            .env_access = Some(allow);
        self
    }

    pub fn on_deny(mut self, action: DenyAction) -> Self {
        self.inner
            .sandbox
            .get_or_insert_with(SandboxSettings::default)
            .on_deny = Some(action);
        self
    }

    pub fn recursive(mut self, enabled: bool) -> Self {
        self.inner
            .sandbox
            .get_or_insert_with(SandboxSettings::default)
            .recursive = Some(enabled);
        self
    }

    pub fn config_format(mut self, format: ConfigFormat) -> Self {
        self.inner
            .sandbox
            .get_or_insert_with(SandboxSettings::default)
            .config_format = Some(format);
        self
    }

    pub fn inherit(mut self, profiles: Vec<String>) -> Self {
        self.inner
            .sandbox
            .get_or_insert_with(SandboxSettings::default)
            .inherit = Some(profiles);
        self
    }

    pub fn session_dir(mut self, config: SessionDirConfig) -> Self {
        self.inner
            .sandbox
            .get_or_insert_with(SandboxSettings::default)
            .session_dir = Some(config);
        self
    }

    pub fn acl_paths(mut self, config: AclPathsConfig) -> Self {
        self.inner
            .sandbox
            .get_or_insert_with(SandboxSettings::default)
            .acl_paths = Some(config);
        self
    }

    pub fn audit(mut self, config: AuditConfig) -> Self {
        self.inner
            .sandbox
            .get_or_insert_with(SandboxSettings::default)
            .audit = Some(config);
        self
    }

    pub fn environment(mut self, config: EnvironmentConfig) -> Self {
        self.inner.environment = Some(config);
        self
    }

    pub fn filesystem_execute(mut self, paths: &[&str]) -> Self {
        self.inner
            .filesystem
            .get_or_insert_with(FilesystemConfig::default)
            .execute = Some(paths.iter().map(|s| s.to_string()).collect());
        self
    }

    pub fn filesystem_deny(mut self, paths: &[&str]) -> Self {
        self.inner
            .filesystem
            .get_or_insert_with(FilesystemConfig::default)
            .deny = Some(paths.iter().map(|s| s.to_string()).collect());
        self
    }

    pub fn filesystem_deny_read(mut self, paths: &[&str]) -> Self {
        self.inner
            .filesystem
            .get_or_insert_with(FilesystemConfig::default)
            .deny_read = Some(paths.iter().map(|s| s.to_string()).collect());
        self
    }

    pub fn filesystem_deny_write(mut self, paths: &[&str]) -> Self {
        self.inner
            .filesystem
            .get_or_insert_with(FilesystemConfig::default)
            .deny_write = Some(paths.iter().map(|s| s.to_string()).collect());
        self
    }

    pub fn filesystem_deny_execute(mut self, paths: &[&str]) -> Self {
        self.inner
            .filesystem
            .get_or_insert_with(FilesystemConfig::default)
            .deny_execute = Some(paths.iter().map(|s| s.to_string()).collect());
        self
    }

    pub fn resolve_symlinks(mut self, enabled: bool) -> Self {
        self.inner
            .filesystem
            .get_or_insert_with(FilesystemConfig::default)
            .resolve_symlinks = Some(enabled);
        self
    }

    /// Consume the builder and produce a validated `SandboxConfig`.
    pub fn build(self) -> Result<SandboxConfig> {
        if let Some(ref policy) = self.inner.policy {
            if let Some(ref default) = policy.default {
                match default.as_str() {
                    "allow" | "deny" | "prompt" => {}
                    other => {
                        return Err(SandboxError::ConfigValidation(format!(
                            "invalid default policy '{other}': must be allow, deny, or prompt"
                        )));
                    }
                }
            }

            check_contradictions(policy)?;
        }

        Ok(self.inner)
    }
}

impl Default for SandboxConfigBuilder {
    fn default() -> Self {
        Self::new()
    }
}

fn make_rule(command: &str, args: &[&str]) -> RuleConfig {
    RuleConfig {
        command: command.to_string(),
        args: if args.is_empty() {
            None
        } else {
            Some(args.iter().map(|s| s.to_string()).collect())
        },
        message: None,
    }
}

/// Emit a validation error if the exact same command appears in both
/// the allow and deny lists (with no args, i.e. blanket rules).
fn check_contradictions(policy: &PolicyConfig) -> Result<()> {
    let allowed: Vec<&str> = policy
        .allow
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter(|r| r.args.is_none())
        .map(|r| r.command.as_str())
        .collect();

    let denied: Vec<&str> = policy
        .deny
        .as_deref()
        .unwrap_or_default()
        .iter()
        .filter(|r| r.args.is_none())
        .map(|r| r.command.as_str())
        .collect();

    for cmd in &allowed {
        if denied.contains(cmd) {
            return Err(SandboxError::ConfigValidation(format!(
                "command '{cmd}' appears in both allow and deny lists"
            )));
        }
    }

    Ok(())
}
