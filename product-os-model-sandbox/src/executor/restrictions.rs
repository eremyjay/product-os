use crate::acl::port::PortRange;
use crate::config::SandboxConfig;

/// Platform-agnostic, pre-computed restriction set derived from `SandboxConfig`.
///
/// Each OS sandbox implementation receives this struct instead of reading raw
/// config, ensuring uniform enforcement across macOS, Linux, and Windows.
#[derive(Debug, Clone, Default)]
pub struct ResolvedRestrictions {
    pub permissions: PermissionFlags,
    pub filesystem: FilesystemRestrictions,
    pub network: NetworkRestrictions,
    pub resources: ResourceRestrictions,
}

#[derive(Debug, Clone)]
pub struct PermissionFlags {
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

impl Default for PermissionFlags {
    fn default() -> Self {
        Self {
            network: true,
            dns: true,
            file_read: true,
            file_write: true,
            process_spawn: true,
            unix_sockets: true,
            ipc: true,
            device_access: true,
            env_access: true,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FilesystemRestrictions {
    pub read_paths: Vec<String>,
    pub write_paths: Vec<String>,
    pub execute_paths: Vec<String>,
    pub deny_paths: Vec<String>,
    pub deny_read_paths: Vec<String>,
    pub deny_write_paths: Vec<String>,
    pub deny_execute_paths: Vec<String>,
    pub resolve_symlinks: bool,
}

#[derive(Debug, Clone, Default)]
pub struct NetworkRestrictions {
    pub allow_hosts: Vec<String>,
    pub deny_hosts: Vec<String>,
    pub deny_tcp_ports: Vec<PortRange>,
    pub deny_udp_ports: Vec<PortRange>,
    pub deny_ip_addresses: Vec<String>,
    pub allow_ip_addresses: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ResourceRestrictions {
    pub max_processes: Option<u32>,
    pub max_memory_mb: Option<u64>,
    pub max_cpu_seconds: Option<u64>,
    pub timeout_seconds: Option<u64>,
    pub max_file_size_mb: Option<u64>,
    pub max_open_files: Option<u64>,
    pub max_stack_size_mb: Option<u64>,
    pub max_file_locks: Option<u64>,
    pub core_dump: bool,
}

impl ResolvedRestrictions {
    pub fn from_config(config: &SandboxConfig) -> Self {
        let resolved = config.resolved_permissions();

        let permissions = PermissionFlags {
            network: resolved.network,
            dns: resolved.dns,
            file_read: resolved.file_read,
            file_write: resolved.file_write,
            process_spawn: resolved.process_spawn,
            unix_sockets: resolved.unix_sockets,
            ipc: resolved.ipc,
            device_access: resolved.device_access,
            env_access: resolved.env_access,
        };

        let filesystem = Self::build_filesystem(config);
        let network = Self::build_network(config);
        let resources = Self::build_resources(config);

        Self {
            permissions,
            filesystem,
            network,
            resources,
        }
    }

    fn build_filesystem(config: &SandboxConfig) -> FilesystemRestrictions {
        let mut fs = FilesystemRestrictions::default();

        if let Some(ref fc) = config.filesystem {
            fs.read_paths = fc.read.clone().unwrap_or_default();
            fs.write_paths = fc.write.clone().unwrap_or_default();
            fs.execute_paths = fc.execute.clone().unwrap_or_default();
            fs.deny_paths = fc.deny.clone().unwrap_or_default();
            fs.deny_read_paths = fc.deny_read.clone().unwrap_or_default();
            fs.deny_write_paths = fc.deny_write.clone().unwrap_or_default();
            fs.deny_execute_paths = fc.deny_execute.clone().unwrap_or_default();
            fs.resolve_symlinks = fc.resolve_symlinks.unwrap_or(true);
        }

        fs
    }

    fn build_network(config: &SandboxConfig) -> NetworkRestrictions {
        let mut net = NetworkRestrictions::default();

        if let Some(ref nc) = config.network {
            if let Some(ref hosts) = nc.allow_hosts {
                net.allow_hosts.extend(hosts.iter().cloned());
            }

            if let Some(ref hosts_acl) = nc.hosts {
                if let Some(ref allow) = hosts_acl.allow {
                    net.allow_hosts.extend(allow.iter().cloned());
                }
                if let Some(ref deny) = hosts_acl.deny {
                    net.deny_hosts.extend(deny.iter().cloned());
                }
            }

            if let Some(ref ip_acl) = nc.ip_addresses {
                if let Some(ref allow) = ip_acl.allow {
                    net.allow_ip_addresses.extend(allow.iter().cloned());
                }
                if let Some(ref deny) = ip_acl.deny {
                    net.deny_ip_addresses.extend(deny.iter().cloned());
                }
            }

            if let Some(ref tcp) = nc.tcp_ports
                && let Some(ref deny) = tcp.deny
            {
                net.deny_tcp_ports.extend(deny.iter().cloned());
            }

            if let Some(ref udp) = nc.udp_ports
                && let Some(ref deny) = udp.deny
            {
                net.deny_udp_ports.extend(deny.iter().cloned());
            }
        }

        net
    }

    fn build_resources(config: &SandboxConfig) -> ResourceRestrictions {
        let mut res = ResourceRestrictions::default();

        if let Some(ref rc) = config.resources {
            res.max_processes = rc.max_processes;
            res.max_memory_mb = rc.max_memory_mb;
            res.max_cpu_seconds = rc.max_cpu_seconds;
            res.timeout_seconds = rc.timeout_seconds;
            res.max_file_size_mb = rc.max_file_size_mb;
            res.max_open_files = rc.max_open_files;
            res.max_stack_size_mb = rc.max_stack_size_mb;
            res.max_file_locks = rc.max_file_locks;
            res.core_dump = rc.core_dump.unwrap_or(false);
        }

        res
    }
}

/// Resolve a path to both its original and canonical form for deny-rule coverage.
pub fn resolve_path_targets(path: &str) -> Vec<String> {
    let mut targets = vec![path.to_string()];
    if let Ok(resolved) = std::fs::canonicalize(path) {
        let resolved_str = resolved.to_string_lossy().to_string();
        if resolved_str != path {
            targets.push(resolved_str);
        }
    }
    targets
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acl::AccessControlList;
    use crate::acl::port::{PortAcl, PortRange};
    use crate::config::*;

    #[test]
    fn from_default_config() {
        let config = SandboxConfig::default();
        let r = ResolvedRestrictions::from_config(&config);
        assert!(r.permissions.network);
        assert!(r.permissions.file_read);
        assert!(r.filesystem.deny_paths.is_empty());
        assert!(r.network.deny_hosts.is_empty());
    }

    #[test]
    fn permissions_from_config() {
        let config = SandboxConfig {
            permissions: Some(PermissionsConfig {
                network: Some(false),
                ipc: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = ResolvedRestrictions::from_config(&config);
        assert!(!r.permissions.network);
        assert!(!r.permissions.dns);
        assert!(!r.permissions.ipc);
        assert!(r.permissions.file_read);
    }

    #[test]
    fn filesystem_deny_paths_collected() {
        let config = SandboxConfig {
            filesystem: Some(FilesystemConfig {
                deny: Some(vec!["/etc/shadow".into()]),
                deny_read: Some(vec!["/secret".into()]),
                deny_write: Some(vec!["/readonly".into()]),
                deny_execute: Some(vec!["/noexec".into()]),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = ResolvedRestrictions::from_config(&config);
        assert_eq!(r.filesystem.deny_paths, vec!["/etc/shadow"]);
        assert_eq!(r.filesystem.deny_read_paths, vec!["/secret"]);
        assert_eq!(r.filesystem.deny_write_paths, vec!["/readonly"]);
        assert_eq!(r.filesystem.deny_execute_paths, vec!["/noexec"]);
    }

    #[test]
    fn network_restrictions_merged() {
        let config = SandboxConfig {
            network: Some(NetworkConfig {
                allow: Some(false),
                allow_hosts: Some(vec!["legacy.host".into()]),
                hosts: Some(AccessControlList {
                    allow: Some(vec!["new.host".into()]),
                    deny: Some(vec!["bad.host".into()]),
                    default: None,
                }),
                tcp_ports: Some(PortAcl {
                    allow: None,
                    deny: Some(vec![PortRange::Single(22)]),
                }),
                udp_ports: Some(PortAcl {
                    allow: None,
                    deny: Some(vec![PortRange::Range {
                        from: 5000,
                        to: 5100,
                    }]),
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = ResolvedRestrictions::from_config(&config);
        assert!(r.network.allow_hosts.contains(&"legacy.host".to_string()));
        assert!(r.network.allow_hosts.contains(&"new.host".to_string()));
        assert_eq!(r.network.deny_hosts, vec!["bad.host"]);
        assert_eq!(r.network.deny_tcp_ports.len(), 1);
        assert_eq!(r.network.deny_udp_ports.len(), 1);
    }

    #[test]
    fn resources_extracted() {
        let config = SandboxConfig {
            resources: Some(ResourceConfig {
                max_processes: Some(10),
                max_memory_mb: Some(512),
                core_dump: Some(true),
                ..Default::default()
            }),
            ..Default::default()
        };
        let r = ResolvedRestrictions::from_config(&config);
        assert_eq!(r.resources.max_processes, Some(10));
        assert_eq!(r.resources.max_memory_mb, Some(512));
        assert!(r.resources.core_dump);
    }
}
