pub mod acl_paths;
pub mod builder;
pub mod environment;
pub mod file;

use std::env;
use std::net::SocketAddr;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::acl::AccessControlList;
use crate::acl::port::PortAcl;
use crate::config::acl_paths::AclPathsConfig;
use crate::config::environment::EnvironmentConfig;
use crate::error::{Result, SandboxError};
use crate::state::AuditConfig;
use crate::workspace::session::SessionDirConfig;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SandboxConfig {
    pub sandbox: Option<SandboxSettings>,
    pub policy: Option<PolicyConfig>,
    pub filesystem: Option<FilesystemConfig>,
    pub network: Option<NetworkConfig>,
    pub resources: Option<ResourceConfig>,
    pub permissions: Option<PermissionsConfig>,
    pub environment: Option<EnvironmentConfig>,
    /// HTTP model gateway / proxy settings (`[gateway]` in TOML).
    pub gateway: Option<GatewayConfig>,
}

/// OpenAI-style API gateway: listen address, upstream URL, and I/O filters.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GatewayConfig {
    /// Bind address, e.g. `127.0.0.1:8742`.
    pub listen: Option<String>,
    /// Upstream base URL, e.g. `https://api.openai.com`.
    pub upstream: Option<String>,
    /// URL path prefix to accept and forward (default `/v1`).
    pub path_prefix: Option<String>,
    /// Environment variable containing a bearer token required by the gateway.
    /// Keeping the secret outside this serializable configuration prevents it
    /// from being persisted in policy bundles or audit output.
    pub auth_token_env: Option<String>,
    pub max_request_body_bytes: Option<u64>,
    pub allowed_models: Option<Vec<String>>,
    pub denied_models: Option<Vec<String>>,
    /// Plain substrings or `/regex/` patterns matched against flattened message text.
    pub deny_message_patterns: Option<Vec<String>>,
    pub max_tokens_cap: Option<u64>,
    pub strip_tools: Option<bool>,
    pub deny_tool_names: Option<Vec<String>>,
    #[serde(default)]
    pub output_on_violation: Option<GatewayOutputViolation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GatewayOutputViolation {
    #[default]
    Block,
    Redact,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DenyAction {
    Deny,
    Prompt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfigFormat {
    Toml,
    Yaml,
    Json,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SandboxSettings {
    pub name: Option<String>,
    pub os_sandbox: Option<bool>,
    pub session_dir: Option<SessionDirConfig>,
    pub acl_paths: Option<AclPathsConfig>,
    pub on_deny: Option<DenyAction>,
    pub config_file: Option<String>,
    pub config_format: Option<ConfigFormat>,
    pub inherit: Option<Vec<String>>,
    pub recursive: Option<bool>,
    pub audit: Option<AuditConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PolicyConfig {
    pub default: Option<String>,
    pub allow: Option<Vec<RuleConfig>>,
    pub deny: Option<Vec<RuleConfig>>,
    pub prompt: Option<Vec<RuleConfig>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuleConfig {
    pub command: String,
    pub args: Option<Vec<String>>,
    pub message: Option<String>,
}

/// ACL file format for command rules using `[[rules]]` tables.
/// Used by commands.allow.toml and commands.deny.toml.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CommandRulesFile {
    pub rules: Option<Vec<RuleConfig>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FilesystemConfig {
    pub read: Option<Vec<String>>,
    pub write: Option<Vec<String>>,
    pub execute: Option<Vec<String>>,
    pub deny: Option<Vec<String>>,
    pub deny_read: Option<Vec<String>>,
    pub deny_write: Option<Vec<String>>,
    pub deny_execute: Option<Vec<String>>,
    pub resolve_symlinks: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NetworkConfig {
    pub allow: Option<bool>,
    pub hosts: Option<AccessControlList>,
    pub ip_addresses: Option<AccessControlList>,
    pub tcp_ports: Option<PortAcl>,
    pub udp_ports: Option<PortAcl>,
    pub urls: Option<AccessControlList>,
    pub allow_hosts: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ResourceConfig {
    pub max_processes: Option<u32>,
    pub max_memory_mb: Option<u64>,
    pub timeout_seconds: Option<u64>,
    pub max_cpu_seconds: Option<u64>,
    pub max_file_size_mb: Option<u64>,
    pub max_open_files: Option<u64>,
    pub max_stack_size_mb: Option<u64>,
    pub max_file_locks: Option<u64>,
    /// Whether core dumps are allowed. Defaults to `false` (disabled) when
    /// OS sandboxing is active, preventing information leaks via crash dumps.
    pub core_dump: Option<bool>,
    pub idle_timeout_seconds: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PermissionsConfig {
    pub network: Option<bool>,
    pub dns: Option<bool>,
    pub file_read: Option<bool>,
    pub file_write: Option<bool>,
    pub process_spawn: Option<bool>,
    pub unix_sockets: Option<bool>,
    pub ipc: Option<bool>,
    pub device_access: Option<bool>,
    pub env_access: Option<bool>,
}

/// Fully resolved permission flags with no `Option` ambiguity.
/// Produced by [`SandboxConfig::resolved_permissions`].
#[derive(Debug, Clone)]
pub struct ResolvedPermissions {
    pub network: bool,
    pub dns: bool,
    pub file_read: bool,
    pub file_write: bool,
    pub process_spawn: bool,
    pub unix_sockets: bool,
    pub ipc: bool,
    pub device_access: bool,
    pub env_access: bool,
}

// ---------------------------------------------------------------------------
// Merge
// ---------------------------------------------------------------------------

impl SandboxConfig {
    /// Merge `other` on top of `self`. Fields present in `other` take priority.
    /// For `Vec`-typed policy rule lists, the lists are concatenated rather than
    /// replaced so that layered configs accumulate rules.
    pub fn merge(self, other: SandboxConfig) -> SandboxConfig {
        SandboxConfig {
            sandbox: merge_option(self.sandbox, other.sandbox, SandboxSettings::merge),
            policy: merge_option(self.policy, other.policy, PolicyConfig::merge),
            filesystem: merge_option(self.filesystem, other.filesystem, FilesystemConfig::merge),
            network: merge_option(self.network, other.network, NetworkConfig::merge),
            resources: merge_option(self.resources, other.resources, ResourceConfig::merge),
            permissions: merge_option(
                self.permissions,
                other.permissions,
                PermissionsConfig::merge,
            ),
            environment: merge_option(
                self.environment,
                other.environment,
                EnvironmentConfig::merge,
            ),
            gateway: merge_option(self.gateway, other.gateway, GatewayConfig::merge),
        }
    }
}

impl GatewayConfig {
    fn merge(self, other: Self) -> Self {
        Self {
            listen: merge_scalar(self.listen, other.listen),
            upstream: merge_scalar(self.upstream, other.upstream),
            path_prefix: merge_scalar(self.path_prefix, other.path_prefix),
            auth_token_env: merge_scalar(self.auth_token_env, other.auth_token_env),
            max_request_body_bytes: merge_scalar(
                self.max_request_body_bytes,
                other.max_request_body_bytes,
            ),
            allowed_models: merge_scalar(self.allowed_models, other.allowed_models),
            denied_models: merge_scalar(self.denied_models, other.denied_models),
            deny_message_patterns: concat_vecs(
                self.deny_message_patterns,
                other.deny_message_patterns,
            ),
            max_tokens_cap: merge_scalar(self.max_tokens_cap, other.max_tokens_cap),
            strip_tools: merge_scalar(self.strip_tools, other.strip_tools),
            deny_tool_names: concat_vecs(self.deny_tool_names, other.deny_tool_names),
            output_on_violation: merge_scalar(self.output_on_violation, other.output_on_violation),
        }
    }

    /// Validate regex patterns and obvious model list issues.
    pub fn validate(&self) -> Result<()> {
        if let Some(ref listen) = self.listen {
            listen.parse::<SocketAddr>().map_err(|_| {
                SandboxError::ConfigValidation(format!(
                    "gateway.listen must be a valid host:port socket address, got '{listen}'"
                ))
            })?;
        }
        if let Some(ref upstream) = self.upstream {
            let parsed = Url::parse(upstream).map_err(|e| {
                SandboxError::ConfigValidation(format!(
                    "gateway.upstream must be a valid absolute URL, got '{upstream}': {e}"
                ))
            })?;
            if parsed.host_str().is_none() {
                return Err(SandboxError::ConfigValidation(format!(
                    "gateway.upstream must include a host, got '{upstream}'"
                )));
            }
            let loopback = parsed.host_str().is_some_and(|host| {
                host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
            });
            if parsed.scheme() != "https" && !(parsed.scheme() == "http" && loopback) {
                return Err(SandboxError::ConfigValidation(
                    "gateway.upstream must use https (http is allowed only for loopback upstreams)"
                        .into(),
                ));
            }
        }
        if let Some(ref prefix) = self.path_prefix
            && (!prefix.starts_with('/') || prefix.contains("://"))
        {
            return Err(SandboxError::ConfigValidation(format!(
                "gateway.path_prefix must start with '/' and be a path prefix, got '{prefix}'"
            )));
        }
        if let Some(ref pats) = self.deny_message_patterns {
            for p in pats {
                if p.len() >= 2 && p.starts_with('/') && p.ends_with('/') {
                    let inner = &p[1..p.len() - 1];
                    regex::Regex::new(inner).map_err(|e| {
                        SandboxError::ConfigValidation(format!(
                            "gateway.deny_message_patterns: invalid regex '{p}': {e}"
                        ))
                    })?;
                }
            }
        }
        if let (Some(allow), Some(deny)) = (&self.allowed_models, &self.denied_models) {
            for m in allow {
                if deny.iter().any(|d| d == m) {
                    return Err(SandboxError::ConfigValidation(format!(
                        "gateway: model '{m}' appears in both allowed_models and denied_models"
                    )));
                }
            }
        }
        Ok(())
    }
}

fn merge_option<T>(base: Option<T>, over: Option<T>, merge_fn: fn(T, T) -> T) -> Option<T> {
    match (base, over) {
        (Some(b), Some(o)) => Some(merge_fn(b, o)),
        (None, o @ Some(_)) => o,
        (b, None) => b,
    }
}

fn merge_scalar<T>(base: Option<T>, over: Option<T>) -> Option<T> {
    over.or(base)
}

fn concat_vecs<T>(base: Option<Vec<T>>, over: Option<Vec<T>>) -> Option<Vec<T>> {
    match (base, over) {
        (Some(mut b), Some(o)) => {
            b.extend(o);
            Some(b)
        }
        (None, o @ Some(_)) => o,
        (b, None) => b,
    }
}

impl SandboxSettings {
    fn merge(self, other: Self) -> Self {
        Self {
            name: merge_scalar(self.name, other.name),
            os_sandbox: merge_scalar(self.os_sandbox, other.os_sandbox),
            session_dir: merge_option(self.session_dir, other.session_dir, SessionDirConfig::merge),
            acl_paths: merge_option(self.acl_paths, other.acl_paths, AclPathsConfig::merge),
            on_deny: merge_scalar(self.on_deny, other.on_deny),
            config_file: merge_scalar(self.config_file, other.config_file),
            config_format: merge_scalar(self.config_format, other.config_format),
            inherit: concat_vecs(self.inherit, other.inherit),
            recursive: merge_scalar(self.recursive, other.recursive),
            audit: merge_option(self.audit, other.audit, AuditConfig::merge),
        }
    }
}

impl PolicyConfig {
    fn merge(self, other: Self) -> Self {
        Self {
            default: merge_scalar(self.default, other.default),
            allow: concat_vecs(self.allow, other.allow),
            deny: concat_vecs(self.deny, other.deny),
            prompt: concat_vecs(self.prompt, other.prompt),
        }
    }
}

impl FilesystemConfig {
    fn merge(self, other: Self) -> Self {
        Self {
            read: merge_scalar(self.read, other.read),
            write: merge_scalar(self.write, other.write),
            execute: merge_scalar(self.execute, other.execute),
            deny: merge_scalar(self.deny, other.deny),
            deny_read: merge_scalar(self.deny_read, other.deny_read),
            deny_write: merge_scalar(self.deny_write, other.deny_write),
            deny_execute: merge_scalar(self.deny_execute, other.deny_execute),
            resolve_symlinks: merge_scalar(self.resolve_symlinks, other.resolve_symlinks),
        }
    }
}

#[allow(deprecated)]
impl NetworkConfig {
    fn merge(self, other: Self) -> Self {
        Self {
            allow: merge_scalar(self.allow, other.allow),
            hosts: merge_option(self.hosts, other.hosts, AccessControlList::merge),
            ip_addresses: merge_option(
                self.ip_addresses,
                other.ip_addresses,
                AccessControlList::merge,
            ),
            tcp_ports: merge_option(self.tcp_ports, other.tcp_ports, PortAcl::merge),
            udp_ports: merge_option(self.udp_ports, other.udp_ports, PortAcl::merge),
            urls: merge_option(self.urls, other.urls, AccessControlList::merge),
            allow_hosts: merge_scalar(self.allow_hosts, other.allow_hosts),
        }
    }
}

impl ResourceConfig {
    fn merge(self, other: Self) -> Self {
        Self {
            max_processes: merge_scalar(self.max_processes, other.max_processes),
            max_memory_mb: merge_scalar(self.max_memory_mb, other.max_memory_mb),
            timeout_seconds: merge_scalar(self.timeout_seconds, other.timeout_seconds),
            max_cpu_seconds: merge_scalar(self.max_cpu_seconds, other.max_cpu_seconds),
            max_file_size_mb: merge_scalar(self.max_file_size_mb, other.max_file_size_mb),
            max_open_files: merge_scalar(self.max_open_files, other.max_open_files),
            max_stack_size_mb: merge_scalar(self.max_stack_size_mb, other.max_stack_size_mb),
            max_file_locks: merge_scalar(self.max_file_locks, other.max_file_locks),
            core_dump: merge_scalar(self.core_dump, other.core_dump),
            idle_timeout_seconds: merge_scalar(
                self.idle_timeout_seconds,
                other.idle_timeout_seconds,
            ),
        }
    }
}

impl PermissionsConfig {
    fn merge(self, other: Self) -> Self {
        Self {
            network: merge_scalar(self.network, other.network),
            dns: merge_scalar(self.dns, other.dns),
            file_read: merge_scalar(self.file_read, other.file_read),
            file_write: merge_scalar(self.file_write, other.file_write),
            process_spawn: merge_scalar(self.process_spawn, other.process_spawn),
            unix_sockets: merge_scalar(self.unix_sockets, other.unix_sockets),
            ipc: merge_scalar(self.ipc, other.ipc),
            device_access: merge_scalar(self.device_access, other.device_access),
            env_access: merge_scalar(self.env_access, other.env_access),
        }
    }
}

// ---------------------------------------------------------------------------
// Convenience constructors
// ---------------------------------------------------------------------------

impl SandboxConfig {
    /// Return a fully-permissive configuration suitable for testing.
    ///
    /// Sets the default command policy to `"allow"` and every permission toggle
    /// to `true`.  Individual settings can still be overridden after
    /// construction via [`SandboxConfig::merge`].
    pub fn permissive() -> Self {
        SandboxConfig {
            policy: Some(PolicyConfig {
                default: Some("allow".to_string()),
                ..Default::default()
            }),
            permissions: Some(PermissionsConfig {
                network: Some(true),
                dns: Some(true),
                file_read: Some(true),
                file_write: Some(true),
                process_spawn: Some(true),
                unix_sockets: Some(true),
                ipc: Some(true),
                device_access: Some(true),
                env_access: Some(true),
            }),
            ..Default::default()
        }
    }
}

// ---------------------------------------------------------------------------
// Resolved permissions
// ---------------------------------------------------------------------------

impl SandboxConfig {
    /// Resolve the effective permissions by combining `[permissions]` defaults
    /// (all `true`) with any explicitly set fields, then applying
    /// "most restrictive wins" against legacy `[network]` / `[filesystem]`
    /// sections.
    pub fn resolved_permissions(&self) -> ResolvedPermissions {
        let p = self.permissions.as_ref();

        let mut network = p.and_then(|p| p.network).unwrap_or(true);
        let mut dns = p.and_then(|p| p.dns).unwrap_or(true);
        let mut file_read = p.and_then(|p| p.file_read).unwrap_or(true);
        let mut file_write = p.and_then(|p| p.file_write).unwrap_or(true);
        let process_spawn = p.and_then(|p| p.process_spawn).unwrap_or(true);
        let unix_sockets = p.and_then(|p| p.unix_sockets).unwrap_or(true);
        let ipc = p.and_then(|p| p.ipc).unwrap_or(true);
        let device_access = p.and_then(|p| p.device_access).unwrap_or(true);
        let env_access = p.and_then(|p| p.env_access).unwrap_or(true);

        // Legacy [network] section can further restrict.
        if let Some(ref net) = self.network
            && net.allow == Some(false)
        {
            network = false;
        }

        // If network is entirely off, DNS is also off.
        if !network {
            dns = false;
        }

        // Legacy [filesystem] with an explicit empty list is restrictive.
        if let Some(ref fs) = self.filesystem {
            if let Some(ref read) = fs.read
                && read.is_empty()
            {
                file_read = false;
            }
            if let Some(ref write) = fs.write
                && write.is_empty()
            {
                file_write = false;
            }
        }

        ResolvedPermissions {
            network,
            dns,
            file_read,
            file_write,
            process_spawn,
            unix_sockets,
            ipc,
            device_access,
            env_access,
        }
    }
}

// ---------------------------------------------------------------------------
// Environment variable overrides
// ---------------------------------------------------------------------------

impl SandboxConfig {
    /// Build a partial `SandboxConfig` from `PRODUCT_OS_MODEL_SANDBOX_*`
    /// environment variables, falling back to legacy
    /// `PRODUCT_OS_CLI_SANDBOX_*` aliases when the canonical names are unset.
    /// Only fields whose corresponding env vars are set will be populated.
    pub fn from_env() -> Result<SandboxConfig> {
        let mut cfg = SandboxConfig::default();

        if let Some((_, val)) = env_var_first(&[
            "PRODUCT_OS_MODEL_SANDBOX_DEFAULT_POLICY",
            "PRODUCT_OS_CLI_SANDBOX_DEFAULT_POLICY",
        ]) {
            cfg.policy.get_or_insert_with(PolicyConfig::default).default = Some(val);
        }

        if let Some((_, val)) = env_var_first(&[
            "PRODUCT_OS_MODEL_SANDBOX_ALLOW",
            "PRODUCT_OS_CLI_SANDBOX_ALLOW",
        ]) {
            let rules = parse_comma_rules(&val);
            cfg.policy.get_or_insert_with(PolicyConfig::default).allow = Some(rules);
        }

        if let Some((_, val)) = env_var_first(&[
            "PRODUCT_OS_MODEL_SANDBOX_DENY",
            "PRODUCT_OS_CLI_SANDBOX_DENY",
        ]) {
            let rules = parse_comma_rules(&val);
            cfg.policy.get_or_insert_with(PolicyConfig::default).deny = Some(rules);
        }

        if let Some((env_key, val)) = env_var_first(&[
            "PRODUCT_OS_MODEL_SANDBOX_TIMEOUT",
            "PRODUCT_OS_CLI_SANDBOX_TIMEOUT",
        ]) {
            let secs: u64 = val.parse().map_err(|_| {
                SandboxError::ConfigValidation(format!(
                    "{env_key} must be a positive integer, got '{val}'"
                ))
            })?;
            cfg.resources
                .get_or_insert_with(ResourceConfig::default)
                .timeout_seconds = Some(secs);
        }

        let u64_env_vars = [
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_MAX_CPU_SECONDS",
                    "PRODUCT_OS_CLI_SANDBOX_MAX_CPU_SECONDS",
                ],
                "max_cpu_seconds",
            ),
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_MAX_FILE_SIZE_MB",
                    "PRODUCT_OS_CLI_SANDBOX_MAX_FILE_SIZE_MB",
                ],
                "max_file_size_mb",
            ),
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_MAX_OPEN_FILES",
                    "PRODUCT_OS_CLI_SANDBOX_MAX_OPEN_FILES",
                ],
                "max_open_files",
            ),
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_MAX_STACK_SIZE_MB",
                    "PRODUCT_OS_CLI_SANDBOX_MAX_STACK_SIZE_MB",
                ],
                "max_stack_size_mb",
            ),
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_MAX_FILE_LOCKS",
                    "PRODUCT_OS_CLI_SANDBOX_MAX_FILE_LOCKS",
                ],
                "max_file_locks",
            ),
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_IDLE_TIMEOUT",
                    "PRODUCT_OS_CLI_SANDBOX_IDLE_TIMEOUT",
                ],
                "idle_timeout_seconds",
            ),
        ];

        for (env_keys, field_name) in &u64_env_vars {
            if let Some((env_key, val)) = env_var_first(env_keys) {
                let n: u64 = val.parse().map_err(|_| {
                    SandboxError::ConfigValidation(format!(
                        "{env_key} must be a positive integer, got '{val}'"
                    ))
                })?;
                let res = cfg.resources.get_or_insert_with(ResourceConfig::default);
                match *field_name {
                    "max_cpu_seconds" => res.max_cpu_seconds = Some(n),
                    "max_file_size_mb" => res.max_file_size_mb = Some(n),
                    "max_open_files" => res.max_open_files = Some(n),
                    "max_stack_size_mb" => res.max_stack_size_mb = Some(n),
                    "max_file_locks" => res.max_file_locks = Some(n),
                    "idle_timeout_seconds" => res.idle_timeout_seconds = Some(n),
                    _ => unreachable!(),
                }
            }
        }

        if let Some((env_key, val)) = env_var_first(&[
            "PRODUCT_OS_MODEL_SANDBOX_CORE_DUMP",
            "PRODUCT_OS_CLI_SANDBOX_CORE_DUMP",
        ]) {
            let flag = parse_bool_env(env_key, &val)?;
            cfg.resources
                .get_or_insert_with(ResourceConfig::default)
                .core_dump = Some(flag);
        }

        if let Some((env_key, val)) = env_var_first(&[
            "PRODUCT_OS_MODEL_SANDBOX_OS_SANDBOX",
            "PRODUCT_OS_CLI_SANDBOX_OS_SANDBOX",
        ]) {
            let enabled = match val.to_lowercase().as_str() {
                "true" | "1" | "yes" => true,
                "false" | "0" | "no" => false,
                _ => {
                    return Err(SandboxError::ConfigValidation(format!(
                        "{env_key} must be true/false, got '{val}'"
                    )));
                }
            };
            cfg.sandbox
                .get_or_insert_with(SandboxSettings::default)
                .os_sandbox = Some(enabled);
        }

        // Permission toggles (PRODUCT_OS_CLI_SANDBOX_PERM_*)
        let perm_vars = [
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_PERM_NETWORK",
                    "PRODUCT_OS_CLI_SANDBOX_PERM_NETWORK",
                ],
                "network",
            ),
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_PERM_DNS",
                    "PRODUCT_OS_CLI_SANDBOX_PERM_DNS",
                ],
                "dns",
            ),
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_PERM_FILE_READ",
                    "PRODUCT_OS_CLI_SANDBOX_PERM_FILE_READ",
                ],
                "file_read",
            ),
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_PERM_FILE_WRITE",
                    "PRODUCT_OS_CLI_SANDBOX_PERM_FILE_WRITE",
                ],
                "file_write",
            ),
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_PERM_PROCESS_SPAWN",
                    "PRODUCT_OS_CLI_SANDBOX_PERM_PROCESS_SPAWN",
                ],
                "process_spawn",
            ),
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_PERM_UNIX_SOCKETS",
                    "PRODUCT_OS_CLI_SANDBOX_PERM_UNIX_SOCKETS",
                ],
                "unix_sockets",
            ),
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_PERM_IPC",
                    "PRODUCT_OS_CLI_SANDBOX_PERM_IPC",
                ],
                "ipc",
            ),
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_PERM_DEVICE_ACCESS",
                    "PRODUCT_OS_CLI_SANDBOX_PERM_DEVICE_ACCESS",
                ],
                "device_access",
            ),
            (
                [
                    "PRODUCT_OS_MODEL_SANDBOX_PERM_ENV_ACCESS",
                    "PRODUCT_OS_CLI_SANDBOX_PERM_ENV_ACCESS",
                ],
                "env_access",
            ),
        ];

        for (env_keys, field_name) in &perm_vars {
            if let Some((env_key, val)) = env_var_first(env_keys) {
                let flag = parse_bool_env(env_key, &val)?;
                let perms = cfg
                    .permissions
                    .get_or_insert_with(PermissionsConfig::default);
                match *field_name {
                    "network" => perms.network = Some(flag),
                    "dns" => perms.dns = Some(flag),
                    "file_read" => perms.file_read = Some(flag),
                    "file_write" => perms.file_write = Some(flag),
                    "process_spawn" => perms.process_spawn = Some(flag),
                    "unix_sockets" => perms.unix_sockets = Some(flag),
                    "ipc" => perms.ipc = Some(flag),
                    "device_access" => perms.device_access = Some(flag),
                    "env_access" => perms.env_access = Some(flag),
                    _ => unreachable!(),
                }
            }
        }

        Ok(cfg)
    }
}

fn parse_bool_env(key: &str, val: &str) -> Result<bool> {
    match val.to_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(SandboxError::ConfigValidation(format!(
            "{key} must be true/false, got '{val}'"
        ))),
    }
}

fn env_var_first<'a, const N: usize>(keys: &'a [&'a str; N]) -> Option<(&'a str, String)> {
    keys.iter()
        .find_map(|key| env::var(key).ok().map(|value| (*key, value)))
}

// ---------------------------------------------------------------------------
// Permission conflict detection
// ---------------------------------------------------------------------------

impl SandboxConfig {
    /// Check for conflicting intent between `[permissions]` and legacy config
    /// sections.  Returns a list of human-readable warning messages.
    pub fn permission_conflict_warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        let perms = self.permissions.as_ref();

        // [permissions].network vs [network].allow
        if let (Some(p), Some(net)) = (perms, &self.network) {
            if p.network == Some(true) && net.allow == Some(false) {
                warnings.push(
                    "[permissions] network=true but [network] allow=false; \
                     the legacy section is more restrictive and will take effect"
                        .into(),
                );
            }
            if p.network == Some(false) && net.allow == Some(true) {
                warnings.push(
                    "[permissions] network=false but [network] allow=true; \
                     the permission toggle is more restrictive and will take effect"
                        .into(),
                );
            }
        }

        // [permissions].file_write vs [filesystem].write = []
        if let (Some(p), Some(fs)) = (perms, &self.filesystem) {
            if p.file_write == Some(true)
                && let Some(ref write) = fs.write
                && write.is_empty()
            {
                warnings.push(
                    "[permissions] file_write=true but [filesystem] write=[] (empty); \
                             the empty write list is more restrictive and will take effect"
                        .into(),
                );
            }
            if p.file_read == Some(true)
                && let Some(ref read) = fs.read
                && read.is_empty()
            {
                warnings.push(
                    "[permissions] file_read=true but [filesystem] read=[] (empty); \
                             the empty read list is more restrictive and will take effect"
                        .into(),
                );
            }
        }

        warnings
    }
}

fn parse_comma_rules(s: &str) -> Vec<RuleConfig> {
    s.split(',')
        .map(|tok| tok.trim())
        .filter(|tok| !tok.is_empty())
        .map(|tok| RuleConfig {
            command: tok.to_string(),
            args: None,
            message: None,
        })
        .collect()
}

#[cfg(test)]
mod tests;
