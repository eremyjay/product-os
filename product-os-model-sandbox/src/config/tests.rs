use super::*;
use crate::config::builder::SandboxConfigBuilder;
use crate::config::file;
use crate::error::SandboxError;

// ---------------------------------------------------------------------------
// TOML parsing
// ---------------------------------------------------------------------------

#[test]
fn parse_full_toml() {
    let toml = r#"
[sandbox]
name = "test"
os_sandbox = true

[policy]
default = "deny"

[[policy.allow]]
command = "ls"

[[policy.allow]]
command = "cat"
args = ["-n"]

[[policy.deny]]
command = "rm"

[[policy.prompt]]
command = "curl"
message = "network access"

[filesystem]
read = ["/usr"]
write = ["/tmp"]
deny = ["/etc/shadow"]

[network]
allow = false
allow_hosts = ["example.com"]

[resources]
max_processes = 10
max_memory_mb = 512
timeout_seconds = 30
"#;

    let cfg = file::from_str(toml).expect("should parse");

    let sandbox = cfg.sandbox.unwrap();
    assert_eq!(sandbox.name.as_deref(), Some("test"));
    assert_eq!(sandbox.os_sandbox, Some(true));

    let policy = cfg.policy.unwrap();
    assert_eq!(policy.default.as_deref(), Some("deny"));
    assert_eq!(policy.allow.as_ref().unwrap().len(), 2);
    assert_eq!(policy.deny.as_ref().unwrap().len(), 1);
    assert_eq!(policy.prompt.as_ref().unwrap().len(), 1);
    assert_eq!(
        policy.prompt.as_ref().unwrap()[0].message.as_deref(),
        Some("network access")
    );

    let fs = cfg.filesystem.unwrap();
    assert_eq!(fs.read.as_ref().unwrap(), &["/usr"]);
    assert_eq!(fs.write.as_ref().unwrap(), &["/tmp"]);
    assert_eq!(fs.deny.as_ref().unwrap(), &["/etc/shadow"]);

    let net = cfg.network.unwrap();
    assert_eq!(net.allow, Some(false));
    assert_eq!(net.allow_hosts.as_ref().unwrap(), &["example.com"]);

    let res = cfg.resources.unwrap();
    assert_eq!(res.max_processes, Some(10));
    assert_eq!(res.max_memory_mb, Some(512));
    assert_eq!(res.timeout_seconds, Some(30));
}

#[test]
fn parse_minimal_toml() {
    let toml = r#"
[policy]
default = "allow"
"#;

    let cfg = file::from_str(toml).expect("should parse");
    assert!(cfg.sandbox.is_none());
    assert_eq!(
        cfg.policy.as_ref().unwrap().default.as_deref(),
        Some("allow")
    );
    assert!(cfg.filesystem.is_none());
    assert!(cfg.network.is_none());
    assert!(cfg.resources.is_none());
}

#[test]
fn invalid_toml_produces_config_parse_error() {
    let bad = "this is [[ not valid toml {{";
    let err = file::from_str(bad).unwrap_err();
    assert!(matches!(err, SandboxError::ConfigParse(_)));
}

// ---------------------------------------------------------------------------
// Builder
// ---------------------------------------------------------------------------

#[test]
fn builder_produces_valid_config() {
    let cfg = SandboxConfigBuilder::new()
        .default_policy("deny")
        .allow("ls", &[])
        .allow("cat", &["-n"])
        .deny("rm", &["-rf"])
        .prompt("curl", &[])
        .filesystem_read(&["/usr"])
        .filesystem_write(&["/tmp"])
        .enable_os_sandbox(true)
        .timeout(30)
        .max_processes(10)
        .build()
        .expect("should build");

    let policy = cfg.policy.unwrap();
    assert_eq!(policy.default.as_deref(), Some("deny"));
    assert_eq!(policy.allow.as_ref().unwrap().len(), 2);
    assert_eq!(policy.deny.as_ref().unwrap().len(), 1);
    assert_eq!(
        policy.deny.as_ref().unwrap()[0].args.as_ref().unwrap(),
        &["-rf"]
    );
    assert_eq!(cfg.sandbox.unwrap().os_sandbox, Some(true));
    assert_eq!(cfg.resources.as_ref().unwrap().timeout_seconds, Some(30));
    assert_eq!(cfg.resources.as_ref().unwrap().max_processes, Some(10));
}

#[test]
fn builder_rejects_invalid_default_policy() {
    let err = SandboxConfigBuilder::new()
        .default_policy("yolo")
        .build()
        .unwrap_err();
    assert!(matches!(err, SandboxError::ConfigValidation(_)));
    assert!(err.to_string().contains("yolo"));
}

#[test]
fn builder_detects_allow_deny_contradiction() {
    let err = SandboxConfigBuilder::new()
        .default_policy("deny")
        .allow("rm", &[])
        .deny("rm", &[])
        .build()
        .unwrap_err();
    assert!(matches!(err, SandboxError::ConfigValidation(_)));
    assert!(err.to_string().contains("rm"));
}

// ---------------------------------------------------------------------------
// Merge
// ---------------------------------------------------------------------------

#[test]
fn merge_scalar_override() {
    let base = SandboxConfig {
        resources: Some(ResourceConfig {
            timeout_seconds: Some(30),
            max_processes: Some(5),
            ..Default::default()
        }),
        ..Default::default()
    };
    let over = SandboxConfig {
        resources: Some(ResourceConfig {
            timeout_seconds: Some(60),
            ..Default::default()
        }),
        ..Default::default()
    };

    let merged = base.merge(over);
    let res = merged.resources.unwrap();
    assert_eq!(res.timeout_seconds, Some(60), "override wins");
    assert_eq!(
        res.max_processes,
        Some(5),
        "base preserved when override is None"
    );
}

#[test]
fn merge_policy_rules_concatenate() {
    let base = SandboxConfig {
        policy: Some(PolicyConfig {
            allow: Some(vec![RuleConfig {
                command: "ls".into(),
                args: None,
                message: None,
            }]),
            ..Default::default()
        }),
        ..Default::default()
    };
    let over = SandboxConfig {
        policy: Some(PolicyConfig {
            allow: Some(vec![RuleConfig {
                command: "cat".into(),
                args: None,
                message: None,
            }]),
            ..Default::default()
        }),
        ..Default::default()
    };

    let merged = base.merge(over);
    let allow = merged.policy.unwrap().allow.unwrap();
    assert_eq!(allow.len(), 2);
    assert_eq!(allow[0].command, "ls");
    assert_eq!(allow[1].command, "cat");
}

#[test]
fn merge_inherit_profiles_concatenate() {
    let base = SandboxConfig {
        sandbox: Some(SandboxSettings {
            inherit: Some(vec!["base".into()]),
            ..Default::default()
        }),
        ..Default::default()
    };
    let over = SandboxConfig {
        sandbox: Some(SandboxSettings {
            inherit: Some(vec!["python".into(), "strict".into()]),
            ..Default::default()
        }),
        ..Default::default()
    };

    let merged = base.merge(over);
    assert_eq!(
        merged.sandbox.unwrap().inherit.unwrap(),
        vec!["base", "python", "strict"]
    );
}

#[test]
fn merge_none_sections_filled_by_override() {
    let base = SandboxConfig::default();
    let over = SandboxConfig {
        network: Some(NetworkConfig {
            allow: Some(true),
            ..Default::default()
        }),
        ..Default::default()
    };

    let merged = base.merge(over);
    assert_eq!(merged.network.unwrap().allow, Some(true));
}

// ---------------------------------------------------------------------------
// Environment variables
// ---------------------------------------------------------------------------

/// Mutex to serialize tests that mutate process-wide env vars. Each
/// env-touching test acquires this lock so they don't race each other.
static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// # Safety
/// These tests mutate process-wide env vars. Callers must hold `ENV_MUTEX`.
unsafe fn set_env(key: &str, val: &str) {
    unsafe { std::env::set_var(key, val) };
}

unsafe fn remove_env(key: &str) {
    unsafe { std::env::remove_var(key) };
}

#[test]
fn from_env_parses_variables() {
    let _lock = ENV_MUTEX.lock().unwrap();
    unsafe {
        set_env("PRODUCT_OS_CLI_SANDBOX_DEFAULT_POLICY", "allow");
        set_env("PRODUCT_OS_CLI_SANDBOX_ALLOW", "ls,cat, echo");
        set_env("PRODUCT_OS_CLI_SANDBOX_DENY", "rm");
        set_env("PRODUCT_OS_CLI_SANDBOX_TIMEOUT", "45");
        set_env("PRODUCT_OS_CLI_SANDBOX_OS_SANDBOX", "true");
    }

    let cfg = SandboxConfig::from_env().expect("should parse env");

    let policy = cfg.policy.unwrap();
    assert_eq!(policy.default.as_deref(), Some("allow"));
    let allow = policy.allow.unwrap();
    assert_eq!(allow.len(), 3);
    assert_eq!(allow[0].command, "ls");
    assert_eq!(allow[1].command, "cat");
    assert_eq!(allow[2].command, "echo");

    let deny = policy.deny.unwrap();
    assert_eq!(deny.len(), 1);
    assert_eq!(deny[0].command, "rm");

    assert_eq!(cfg.resources.unwrap().timeout_seconds, Some(45));
    assert_eq!(cfg.sandbox.unwrap().os_sandbox, Some(true));

    unsafe {
        remove_env("PRODUCT_OS_CLI_SANDBOX_DEFAULT_POLICY");
        remove_env("PRODUCT_OS_CLI_SANDBOX_ALLOW");
        remove_env("PRODUCT_OS_CLI_SANDBOX_DENY");
        remove_env("PRODUCT_OS_CLI_SANDBOX_TIMEOUT");
        remove_env("PRODUCT_OS_CLI_SANDBOX_OS_SANDBOX");
    }
}

#[test]
fn from_env_prefers_canonical_variable_names() {
    let _lock = ENV_MUTEX.lock().unwrap();
    unsafe {
        set_env("PRODUCT_OS_MODEL_SANDBOX_DEFAULT_POLICY", "prompt");
        set_env("PRODUCT_OS_CLI_SANDBOX_DEFAULT_POLICY", "allow");
    }

    let cfg = SandboxConfig::from_env().expect("should parse env");
    assert_eq!(cfg.policy.unwrap().default.as_deref(), Some("prompt"));

    unsafe {
        remove_env("PRODUCT_OS_MODEL_SANDBOX_DEFAULT_POLICY");
        remove_env("PRODUCT_OS_CLI_SANDBOX_DEFAULT_POLICY");
    }
}

#[test]
fn from_env_invalid_timeout() {
    let _lock = ENV_MUTEX.lock().unwrap();
    unsafe { set_env("PRODUCT_OS_CLI_SANDBOX_TIMEOUT", "not_a_number") };
    let err = SandboxConfig::from_env().unwrap_err();
    assert!(matches!(err, SandboxError::ConfigValidation(_)));
    unsafe { remove_env("PRODUCT_OS_CLI_SANDBOX_TIMEOUT") };
}

#[test]
fn from_env_invalid_os_sandbox() {
    let _lock = ENV_MUTEX.lock().unwrap();
    unsafe { set_env("PRODUCT_OS_CLI_SANDBOX_OS_SANDBOX", "maybe") };
    let err = SandboxConfig::from_env().unwrap_err();
    assert!(matches!(err, SandboxError::ConfigValidation(_)));
    unsafe { remove_env("PRODUCT_OS_CLI_SANDBOX_OS_SANDBOX") };
}

// ---------------------------------------------------------------------------
// Example config file
// ---------------------------------------------------------------------------

#[test]
fn example_config_parses() {
    let example = include_str!("../../config.example.toml");
    let cfg = file::from_str(example).expect("example config should parse");
    assert!(cfg.policy.is_some());
    assert!(cfg.sandbox.is_some());
    assert!(cfg.filesystem.is_some());
    assert!(cfg.resources.is_some());
    assert!(cfg.permissions.is_some());
}

// ---------------------------------------------------------------------------
// Permissions TOML parsing
// ---------------------------------------------------------------------------

#[test]
fn parse_permissions_toml() {
    let toml = r#"
[permissions]
network = false
dns = true
file_read = true
file_write = false
process_spawn = false
unix_sockets = true
ipc = false
device_access = true
env_access = false
"#;

    let cfg = file::from_str(toml).expect("should parse");
    let p = cfg.permissions.unwrap();
    assert_eq!(p.network, Some(false));
    assert_eq!(p.dns, Some(true));
    assert_eq!(p.file_read, Some(true));
    assert_eq!(p.file_write, Some(false));
    assert_eq!(p.process_spawn, Some(false));
    assert_eq!(p.unix_sockets, Some(true));
    assert_eq!(p.ipc, Some(false));
    assert_eq!(p.device_access, Some(true));
    assert_eq!(p.env_access, Some(false));
}

#[test]
fn parse_partial_permissions_toml() {
    let toml = r#"
[permissions]
network = false
"#;

    let cfg = file::from_str(toml).expect("should parse");
    let p = cfg.permissions.unwrap();
    assert_eq!(p.network, Some(false));
    assert_eq!(p.dns, None);
    assert_eq!(p.file_read, None);
}

// ---------------------------------------------------------------------------
// Permissions merge
// ---------------------------------------------------------------------------

#[test]
fn permissions_merge_scalar_override() {
    let base = SandboxConfig {
        permissions: Some(PermissionsConfig {
            network: Some(true),
            file_write: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    };
    let over = SandboxConfig {
        permissions: Some(PermissionsConfig {
            network: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    };

    let merged = base.merge(over);
    let p = merged.permissions.unwrap();
    assert_eq!(p.network, Some(false), "override wins");
    assert_eq!(p.file_write, Some(false), "base preserved");
}

#[test]
fn permissions_merge_none_base_filled_by_override() {
    let base = SandboxConfig::default();
    let over = SandboxConfig {
        permissions: Some(PermissionsConfig {
            ipc: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    };

    let merged = base.merge(over);
    assert_eq!(merged.permissions.unwrap().ipc, Some(false));
}

// ---------------------------------------------------------------------------
// Resolved permissions
// ---------------------------------------------------------------------------

#[test]
fn resolved_permissions_all_default() {
    let cfg = SandboxConfig::default();
    let p = cfg.resolved_permissions();
    assert!(p.network);
    assert!(p.dns);
    assert!(p.file_read);
    assert!(p.file_write);
    assert!(p.process_spawn);
    assert!(p.unix_sockets);
    assert!(p.ipc);
    assert!(p.device_access);
    assert!(p.env_access);
}

#[test]
fn resolved_permissions_explicit_false() {
    let cfg = SandboxConfig {
        permissions: Some(PermissionsConfig {
            network: Some(false),
            file_write: Some(false),
            process_spawn: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    };
    let p = cfg.resolved_permissions();
    assert!(!p.network);
    assert!(!p.dns, "dns should be false when network is false");
    assert!(p.file_read);
    assert!(!p.file_write);
    assert!(!p.process_spawn);
    assert!(p.unix_sockets);
}

#[test]
fn resolved_permissions_legacy_network_restricts() {
    let cfg = SandboxConfig {
        permissions: Some(PermissionsConfig {
            network: Some(true),
            ..Default::default()
        }),
        network: Some(NetworkConfig {
            allow: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    };
    let p = cfg.resolved_permissions();
    assert!(!p.network, "legacy network.allow=false should restrict");
    assert!(!p.dns, "dns blocked when network is blocked");
}

#[test]
fn resolved_permissions_legacy_empty_write_restricts() {
    let cfg = SandboxConfig {
        permissions: Some(PermissionsConfig {
            file_write: Some(true),
            ..Default::default()
        }),
        filesystem: Some(FilesystemConfig {
            write: Some(vec![]),
            ..Default::default()
        }),
        ..Default::default()
    };
    let p = cfg.resolved_permissions();
    assert!(!p.file_write, "empty write list should restrict");
}

#[test]
fn resolved_permissions_legacy_empty_read_restricts() {
    let cfg = SandboxConfig {
        filesystem: Some(FilesystemConfig {
            read: Some(vec![]),
            ..Default::default()
        }),
        ..Default::default()
    };
    let p = cfg.resolved_permissions();
    assert!(!p.file_read, "empty read list should restrict");
}

#[test]
fn resolved_permissions_dns_independent_when_network_allowed() {
    let cfg = SandboxConfig {
        permissions: Some(PermissionsConfig {
            network: Some(true),
            dns: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    };
    let p = cfg.resolved_permissions();
    assert!(p.network);
    assert!(
        !p.dns,
        "dns can be explicitly denied while network is allowed"
    );
}

// ---------------------------------------------------------------------------
// Conflict warnings
// ---------------------------------------------------------------------------

#[test]
fn conflict_warning_network_allow_true_vs_legacy_false() {
    let cfg = SandboxConfig {
        permissions: Some(PermissionsConfig {
            network: Some(true),
            ..Default::default()
        }),
        network: Some(NetworkConfig {
            allow: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    };
    let warnings = cfg.permission_conflict_warnings();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("network"));
}

#[test]
fn conflict_warning_network_false_vs_legacy_true() {
    let cfg = SandboxConfig {
        permissions: Some(PermissionsConfig {
            network: Some(false),
            ..Default::default()
        }),
        network: Some(NetworkConfig {
            allow: Some(true),
            ..Default::default()
        }),
        ..Default::default()
    };
    let warnings = cfg.permission_conflict_warnings();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("network"));
}

#[test]
fn conflict_warning_file_write_vs_empty_list() {
    let cfg = SandboxConfig {
        permissions: Some(PermissionsConfig {
            file_write: Some(true),
            ..Default::default()
        }),
        filesystem: Some(FilesystemConfig {
            write: Some(vec![]),
            ..Default::default()
        }),
        ..Default::default()
    };
    let warnings = cfg.permission_conflict_warnings();
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].contains("file_write"));
}

#[test]
fn no_conflict_warning_when_consistent() {
    let cfg = SandboxConfig {
        permissions: Some(PermissionsConfig {
            network: Some(false),
            ..Default::default()
        }),
        network: Some(NetworkConfig {
            allow: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    };
    let warnings = cfg.permission_conflict_warnings();
    assert!(warnings.is_empty());
}

#[test]
fn no_conflict_warning_when_no_permissions_section() {
    let cfg = SandboxConfig {
        network: Some(NetworkConfig {
            allow: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    };
    let warnings = cfg.permission_conflict_warnings();
    assert!(warnings.is_empty());
}

// ---------------------------------------------------------------------------
// Builder permission methods
// ---------------------------------------------------------------------------

#[test]
fn builder_permission_toggles() {
    let cfg = SandboxConfigBuilder::new()
        .default_policy("allow")
        .allow_network(false)
        .allow_dns(false)
        .allow_file_read(true)
        .allow_file_write(false)
        .allow_process_spawn(false)
        .allow_unix_sockets(true)
        .allow_ipc(false)
        .allow_device_access(true)
        .allow_env_access(false)
        .build()
        .expect("should build");

    let p = cfg.permissions.unwrap();
    assert_eq!(p.network, Some(false));
    assert_eq!(p.dns, Some(false));
    assert_eq!(p.file_read, Some(true));
    assert_eq!(p.file_write, Some(false));
    assert_eq!(p.process_spawn, Some(false));
    assert_eq!(p.unix_sockets, Some(true));
    assert_eq!(p.ipc, Some(false));
    assert_eq!(p.device_access, Some(true));
    assert_eq!(p.env_access, Some(false));
}

// ---------------------------------------------------------------------------
// Environment variable permissions
// ---------------------------------------------------------------------------

#[test]
fn from_env_parses_permission_vars() {
    let _lock = ENV_MUTEX.lock().unwrap();
    unsafe {
        set_env("PRODUCT_OS_CLI_SANDBOX_PERM_NETWORK", "false");
        set_env("PRODUCT_OS_CLI_SANDBOX_PERM_FILE_WRITE", "no");
        set_env("PRODUCT_OS_CLI_SANDBOX_PERM_IPC", "0");
    }

    let cfg = SandboxConfig::from_env().expect("should parse env");
    let p = cfg.permissions.unwrap();
    assert_eq!(p.network, Some(false));
    assert_eq!(p.file_write, Some(false));
    assert_eq!(p.ipc, Some(false));
    assert_eq!(p.dns, None, "unset vars should be None");

    unsafe {
        remove_env("PRODUCT_OS_CLI_SANDBOX_PERM_NETWORK");
        remove_env("PRODUCT_OS_CLI_SANDBOX_PERM_FILE_WRITE");
        remove_env("PRODUCT_OS_CLI_SANDBOX_PERM_IPC");
    }
}

#[test]
fn from_env_invalid_permission_var() {
    let _lock = ENV_MUTEX.lock().unwrap();
    unsafe { set_env("PRODUCT_OS_CLI_SANDBOX_PERM_DEVICE_ACCESS", "maybe") };
    let err = SandboxConfig::from_env().unwrap_err();
    assert!(matches!(err, SandboxError::ConfigValidation(_)));
    assert!(
        err.to_string()
            .contains("PRODUCT_OS_CLI_SANDBOX_PERM_DEVICE_ACCESS")
    );
    unsafe { remove_env("PRODUCT_OS_CLI_SANDBOX_PERM_DEVICE_ACCESS") };
}

// ---------------------------------------------------------------------------
// Extended resource config
// ---------------------------------------------------------------------------

#[test]
fn parse_extended_resource_config() {
    let toml = r#"
[resources]
max_processes = 5
max_memory_mb = 256
timeout_seconds = 60
max_cpu_seconds = 30
max_file_size_mb = 100
max_open_files = 128
max_stack_size_mb = 4
max_file_locks = 32
core_dump = false
idle_timeout_seconds = 15
"#;

    let cfg = file::from_str(toml).expect("should parse");
    let res = cfg.resources.unwrap();
    assert_eq!(res.max_processes, Some(5));
    assert_eq!(res.max_memory_mb, Some(256));
    assert_eq!(res.timeout_seconds, Some(60));
    assert_eq!(res.max_cpu_seconds, Some(30));
    assert_eq!(res.max_file_size_mb, Some(100));
    assert_eq!(res.max_open_files, Some(128));
    assert_eq!(res.max_stack_size_mb, Some(4));
    assert_eq!(res.max_file_locks, Some(32));
    assert_eq!(res.core_dump, Some(false));
    assert_eq!(res.idle_timeout_seconds, Some(15));
}

#[test]
fn parse_partial_resource_config_defaults_to_none() {
    let toml = r#"
[resources]
max_processes = 3
"#;

    let cfg = file::from_str(toml).expect("should parse");
    let res = cfg.resources.unwrap();
    assert_eq!(res.max_processes, Some(3));
    assert_eq!(res.max_cpu_seconds, None);
    assert_eq!(res.max_file_size_mb, None);
    assert_eq!(res.max_open_files, None);
    assert_eq!(res.core_dump, None);
    assert_eq!(res.idle_timeout_seconds, None);
}

#[test]
fn resource_merge_extended_fields() {
    let base = SandboxConfig {
        resources: Some(ResourceConfig {
            max_cpu_seconds: Some(30),
            max_file_size_mb: Some(100),
            max_open_files: Some(64),
            core_dump: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    };
    let over = SandboxConfig {
        resources: Some(ResourceConfig {
            max_cpu_seconds: Some(60),
            idle_timeout_seconds: Some(10),
            ..Default::default()
        }),
        ..Default::default()
    };

    let merged = base.merge(over);
    let res = merged.resources.unwrap();
    assert_eq!(res.max_cpu_seconds, Some(60), "override wins");
    assert_eq!(res.max_file_size_mb, Some(100), "base preserved");
    assert_eq!(res.max_open_files, Some(64), "base preserved");
    assert_eq!(res.core_dump, Some(false), "base preserved");
    assert_eq!(res.idle_timeout_seconds, Some(10), "override fills None");
}

#[test]
fn builder_extended_resource_methods() {
    let cfg = SandboxConfigBuilder::new()
        .default_policy("allow")
        .max_memory_mb(512)
        .max_cpu_seconds(60)
        .max_file_size_mb(100)
        .max_open_files(256)
        .max_stack_size_mb(8)
        .max_file_locks(32)
        .core_dump(false)
        .idle_timeout(15)
        .build()
        .expect("should build");

    let res = cfg.resources.unwrap();
    assert_eq!(res.max_memory_mb, Some(512));
    assert_eq!(res.max_cpu_seconds, Some(60));
    assert_eq!(res.max_file_size_mb, Some(100));
    assert_eq!(res.max_open_files, Some(256));
    assert_eq!(res.max_stack_size_mb, Some(8));
    assert_eq!(res.max_file_locks, Some(32));
    assert_eq!(res.core_dump, Some(false));
    assert_eq!(res.idle_timeout_seconds, Some(15));
}

#[test]
fn from_env_extended_resource_vars() {
    let _lock = ENV_MUTEX.lock().unwrap();
    unsafe {
        set_env("PRODUCT_OS_CLI_SANDBOX_MAX_CPU_SECONDS", "45");
        set_env("PRODUCT_OS_CLI_SANDBOX_MAX_FILE_SIZE_MB", "200");
        set_env("PRODUCT_OS_CLI_SANDBOX_MAX_OPEN_FILES", "512");
        set_env("PRODUCT_OS_CLI_SANDBOX_CORE_DUMP", "true");
        set_env("PRODUCT_OS_CLI_SANDBOX_IDLE_TIMEOUT", "20");
    }

    let cfg = SandboxConfig::from_env().expect("should parse env");
    let res = cfg.resources.unwrap();
    assert_eq!(res.max_cpu_seconds, Some(45));
    assert_eq!(res.max_file_size_mb, Some(200));
    assert_eq!(res.max_open_files, Some(512));
    assert_eq!(res.core_dump, Some(true));
    assert_eq!(res.idle_timeout_seconds, Some(20));

    unsafe {
        remove_env("PRODUCT_OS_CLI_SANDBOX_MAX_CPU_SECONDS");
        remove_env("PRODUCT_OS_CLI_SANDBOX_MAX_FILE_SIZE_MB");
        remove_env("PRODUCT_OS_CLI_SANDBOX_MAX_OPEN_FILES");
        remove_env("PRODUCT_OS_CLI_SANDBOX_CORE_DUMP");
        remove_env("PRODUCT_OS_CLI_SANDBOX_IDLE_TIMEOUT");
    }
}

#[test]
fn from_env_invalid_max_cpu_seconds() {
    let _lock = ENV_MUTEX.lock().unwrap();
    unsafe { set_env("PRODUCT_OS_CLI_SANDBOX_MAX_CPU_SECONDS", "abc") };
    let err = SandboxConfig::from_env().unwrap_err();
    assert!(matches!(err, SandboxError::ConfigValidation(_)));
    assert!(err.to_string().contains("MAX_CPU_SECONDS"));
    unsafe { remove_env("PRODUCT_OS_CLI_SANDBOX_MAX_CPU_SECONDS") };
}

#[test]
fn from_env_invalid_core_dump() {
    let _lock = ENV_MUTEX.lock().unwrap();
    unsafe { set_env("PRODUCT_OS_CLI_SANDBOX_CORE_DUMP", "dunno") };
    let err = SandboxConfig::from_env().unwrap_err();
    assert!(matches!(err, SandboxError::ConfigValidation(_)));
    assert!(err.to_string().contains("CORE_DUMP"));
    unsafe { remove_env("PRODUCT_OS_CLI_SANDBOX_CORE_DUMP") };
}

// ---------------------------------------------------------------------------
// Example ACL files
// ---------------------------------------------------------------------------

#[test]
fn example_acl_commands_allow_parses() {
    let toml = include_str!("../../examples/acl/commands.allow.toml");
    let acl: CommandRulesFile = toml::from_str(toml).expect("commands.allow.toml should parse");
    let rules = acl.rules.as_ref().unwrap();
    assert_eq!(rules.len(), 5);
    assert_eq!(rules[0].command, "ls");
    assert_eq!(rules[3].command, "cargo-*");
}

#[test]
fn example_acl_commands_deny_parses() {
    let toml = include_str!("../../examples/acl/commands.deny.toml");
    let acl: CommandRulesFile = toml::from_str(toml).expect("commands.deny.toml should parse");
    let rules = acl.rules.as_ref().unwrap();
    assert_eq!(rules.len(), 3);
    assert_eq!(rules[0].command, "rm");
    assert_eq!(rules[0].args.as_ref().unwrap(), &["-rf", "*"]);
}

#[test]
fn example_acl_filesystem_parses() {
    let allow = include_str!("../../examples/acl/filesystem.allow.toml");
    let _: FilesystemConfig = toml::from_str(allow).expect("filesystem.allow.toml should parse");

    let deny = include_str!("../../examples/acl/filesystem.deny.toml");
    let fs: FilesystemConfig = toml::from_str(deny).expect("filesystem.deny.toml should parse");
    assert_eq!(fs.deny.as_ref().unwrap(), &["/etc/shadow", "/etc/passwd"]);
}

#[test]
fn example_acl_network_deny_parses() {
    let toml = include_str!("../../examples/acl/network.deny.toml");
    let _: NetworkConfig = toml::from_str(toml).expect("network.deny.toml should parse");
}

#[test]
fn example_acl_environment_deny_parses() {
    let toml = include_str!("../../examples/acl/environment.deny.toml");
    let env: EnvironmentConfig = toml::from_str(toml).expect("environment.deny.toml should parse");
    assert_eq!(
        env.deny.as_ref().unwrap(),
        &["AWS_*", "*_SECRET*", "*_TOKEN*"]
    );
}

#[test]
fn example_acl_signals_parses() {
    use crate::acl::signals::SignalConfig;

    let allow = include_str!("../../examples/acl/signals.allow.toml");
    let sig: SignalConfig = toml::from_str(allow).expect("signals.allow.toml should parse");
    assert_eq!(sig.allow.as_ref().unwrap().len(), 2);
    assert_eq!(sig.allow.as_ref().unwrap()[0].signal, "SIGTERM");
    assert_eq!(
        sig.allow.as_ref().unwrap()[0].target.as_deref(),
        Some("children")
    );

    let deny = include_str!("../../examples/acl/signals.deny.toml");
    let sig: SignalConfig = toml::from_str(deny).expect("signals.deny.toml should parse");
    assert_eq!(sig.deny.as_ref().unwrap().len(), 1);
    assert_eq!(sig.deny.as_ref().unwrap()[0].signal, "SIGKILL");
}

// ---------------------------------------------------------------------------
// SandboxConfig::permissive()
// ---------------------------------------------------------------------------

#[test]
fn permissive_config_allows_everything() {
    let cfg = SandboxConfig::permissive();

    let policy = cfg.policy.as_ref().unwrap();
    assert_eq!(policy.default.as_deref(), Some("allow"));

    let p = cfg.resolved_permissions();
    assert!(p.network);
    assert!(p.dns);
    assert!(p.file_read);
    assert!(p.file_write);
    assert!(p.process_spawn);
    assert!(p.unix_sockets);
    assert!(p.ipc);
    assert!(p.device_access);
    assert!(p.env_access);
}

#[test]
fn permissive_config_can_be_narrowed_via_merge() {
    let base = SandboxConfig::permissive();
    let restriction = SandboxConfig {
        permissions: Some(PermissionsConfig {
            network: Some(false),
            ..Default::default()
        }),
        ..Default::default()
    };

    let merged = base.merge(restriction);
    let p = merged.resolved_permissions();
    assert!(!p.network, "merge should restrict network");
    assert!(p.file_write, "other permissions should remain allowed");
}

// ---------------------------------------------------------------------------
// SandboxConfigBuilder::test_mode()
// ---------------------------------------------------------------------------

#[test]
fn test_mode_allows_everything() {
    let cfg = SandboxConfigBuilder::new()
        .test_mode()
        .build()
        .expect("should build");

    assert_eq!(
        cfg.policy.as_ref().unwrap().default.as_deref(),
        Some("allow")
    );

    let p = cfg.resolved_permissions();
    assert!(p.network);
    assert!(p.dns);
    assert!(p.file_read);
    assert!(p.file_write);
    assert!(p.process_spawn);
    assert!(p.unix_sockets);
    assert!(p.ipc);
    assert!(p.device_access);
    assert!(p.env_access);
}

#[test]
fn test_mode_can_be_narrowed() {
    let cfg = SandboxConfigBuilder::new()
        .test_mode()
        .deny("rm", &[])
        .allow_network(false)
        .build()
        .expect("should build");

    let policy = cfg.policy.as_ref().unwrap();
    assert_eq!(policy.default.as_deref(), Some("allow"));
    assert_eq!(policy.deny.as_ref().unwrap().len(), 1);
    assert_eq!(policy.deny.as_ref().unwrap()[0].command, "rm");

    let p = cfg.resolved_permissions();
    assert!(!p.network, "network should be restricted after narrowing");
    assert!(p.file_write, "other permissions should remain allowed");
}

// ---------------------------------------------------------------------------
// Filesystem deny builder methods
// ---------------------------------------------------------------------------

#[test]
fn builder_filesystem_deny_read() {
    let cfg = SandboxConfigBuilder::new()
        .default_policy("allow")
        .filesystem_deny_read(&["/root/.ssh", "/etc/shadow"])
        .build()
        .expect("should build");

    let fs = cfg.filesystem.unwrap();
    assert_eq!(
        fs.deny_read.as_ref().unwrap(),
        &["/root/.ssh", "/etc/shadow"]
    );
}

#[test]
fn builder_filesystem_deny_write() {
    let cfg = SandboxConfigBuilder::new()
        .default_policy("allow")
        .filesystem_deny_write(&["/usr", "/bin"])
        .build()
        .expect("should build");

    let fs = cfg.filesystem.unwrap();
    assert_eq!(fs.deny_write.as_ref().unwrap(), &["/usr", "/bin"]);
}

#[test]
fn builder_filesystem_deny_execute() {
    let cfg = SandboxConfigBuilder::new()
        .default_policy("allow")
        .filesystem_deny_execute(&["/tmp"])
        .build()
        .expect("should build");

    let fs = cfg.filesystem.unwrap();
    assert_eq!(fs.deny_execute.as_ref().unwrap(), &["/tmp"]);
}

#[test]
fn builder_all_filesystem_methods_compose() {
    let cfg = SandboxConfigBuilder::new()
        .default_policy("deny")
        .filesystem_read(&["/usr"])
        .filesystem_write(&["/tmp"])
        .filesystem_execute(&["/usr/bin"])
        .filesystem_deny(&["/etc/shadow"])
        .filesystem_deny_read(&["/root"])
        .filesystem_deny_write(&["/usr"])
        .filesystem_deny_execute(&["/tmp"])
        .build()
        .expect("should build");

    let fs = cfg.filesystem.unwrap();
    assert_eq!(fs.read.as_ref().unwrap(), &["/usr"]);
    assert_eq!(fs.write.as_ref().unwrap(), &["/tmp"]);
    assert_eq!(fs.execute.as_ref().unwrap(), &["/usr/bin"]);
    assert_eq!(fs.deny.as_ref().unwrap(), &["/etc/shadow"]);
    assert_eq!(fs.deny_read.as_ref().unwrap(), &["/root"]);
    assert_eq!(fs.deny_write.as_ref().unwrap(), &["/usr"]);
    assert_eq!(fs.deny_execute.as_ref().unwrap(), &["/tmp"]);
}

// ---------------------------------------------------------------------------
// Network ACL builder methods
// ---------------------------------------------------------------------------

#[test]
fn builder_network_hosts() {
    use crate::acl::AccessControlList;

    let acl = AccessControlList {
        allow: Some(vec!["*.trusted.com".into()]),
        deny: Some(vec!["*.malware.org".into()]),
        default: None,
    };

    let cfg = SandboxConfigBuilder::new()
        .default_policy("allow")
        .network_hosts(acl)
        .build()
        .expect("should build");

    let hosts = cfg.network.unwrap().hosts.unwrap();
    assert_eq!(hosts.allow.as_ref().unwrap(), &["*.trusted.com"]);
    assert_eq!(hosts.deny.as_ref().unwrap(), &["*.malware.org"]);
}

#[test]
fn builder_network_ip_addresses() {
    use crate::acl::AccessControlList;

    let acl = AccessControlList {
        allow: Some(vec!["10.0.0.0/8".into()]),
        deny: Some(vec!["0.0.0.0/0".into()]),
        default: None,
    };

    let cfg = SandboxConfigBuilder::new()
        .default_policy("allow")
        .network_ip_addresses(acl)
        .build()
        .expect("should build");

    let ips = cfg.network.unwrap().ip_addresses.unwrap();
    assert_eq!(ips.allow.as_ref().unwrap(), &["10.0.0.0/8"]);
    assert_eq!(ips.deny.as_ref().unwrap(), &["0.0.0.0/0"]);
}

#[test]
fn builder_network_tcp_ports() {
    use crate::acl::port::{PortAcl, PortRange};

    let acl = PortAcl {
        allow: Some(vec![PortRange::Single(443), PortRange::Single(80)]),
        deny: Some(vec![PortRange::Single(22)]),
    };

    let cfg = SandboxConfigBuilder::new()
        .default_policy("allow")
        .network_tcp_ports(acl)
        .build()
        .expect("should build");

    let tcp = cfg.network.unwrap().tcp_ports.unwrap();
    assert_eq!(tcp.allow.as_ref().unwrap().len(), 2);
    assert_eq!(tcp.deny.as_ref().unwrap().len(), 1);
}

#[test]
fn builder_network_udp_ports() {
    use crate::acl::port::{PortAcl, PortRange};

    let acl = PortAcl {
        allow: None,
        deny: Some(vec![PortRange::Single(53)]),
    };

    let cfg = SandboxConfigBuilder::new()
        .default_policy("allow")
        .network_udp_ports(acl)
        .build()
        .expect("should build");

    let udp = cfg.network.unwrap().udp_ports.unwrap();
    assert!(udp.allow.is_none());
    assert_eq!(udp.deny.as_ref().unwrap().len(), 1);
}

#[test]
fn builder_network_urls() {
    use crate::acl::AccessControlList;

    let acl = AccessControlList {
        allow: Some(vec!["https://api.example.com/*".into()]),
        deny: None,
        default: None,
    };

    let cfg = SandboxConfigBuilder::new()
        .default_policy("allow")
        .network_urls(acl)
        .build()
        .expect("should build");

    let urls = cfg.network.unwrap().urls.unwrap();
    assert_eq!(urls.allow.as_ref().unwrap(), &["https://api.example.com/*"]);
}

#[test]
fn builder_network_allow_hosts() {
    let cfg = SandboxConfigBuilder::new()
        .default_policy("allow")
        .network_allow_hosts(&["api.example.com", "registry.npmjs.org"])
        .build()
        .expect("should build");

    let net = cfg.network.unwrap();
    assert_eq!(
        net.allow_hosts.as_ref().unwrap(),
        &["api.example.com", "registry.npmjs.org"]
    );
}

#[test]
fn builder_network_methods_compose() {
    use crate::acl::AccessControlList;
    use crate::acl::port::{PortAcl, PortRange};

    let cfg = SandboxConfigBuilder::new()
        .default_policy("deny")
        .network_allow(true)
        .network_allow_hosts(&["trusted.com"])
        .network_hosts(AccessControlList {
            allow: Some(vec!["*.trusted.com".into()]),
            deny: Some(vec!["*.evil.com".into()]),
            default: None,
        })
        .network_tcp_ports(PortAcl {
            allow: Some(vec![PortRange::Single(443)]),
            deny: Some(vec![PortRange::Single(22)]),
        })
        .build()
        .expect("should build");

    let net = cfg.network.unwrap();
    assert_eq!(net.allow, Some(true));
    assert_eq!(net.allow_hosts.as_ref().unwrap(), &["trusted.com"]);
    assert!(net.hosts.is_some());
    assert!(net.tcp_ports.is_some());
}

#[test]
fn gateway_rejects_non_loopback_http_upstream() {
    let gateway = GatewayConfig {
        upstream: Some("http://api.example.com".into()),
        ..Default::default()
    };
    assert!(gateway.validate().is_err());
}

#[test]
fn gateway_accepts_https_and_loopback_http_upstreams() {
    for upstream in ["https://api.example.com", "http://127.0.0.1:8080"] {
        let gateway = GatewayConfig {
            upstream: Some(upstream.into()),
            ..Default::default()
        };
        assert!(gateway.validate().is_ok(), "{upstream}");
    }
}
