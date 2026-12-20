use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AclPathsConfig {
    pub directories: Option<Vec<String>>,
    pub commands_allow: Option<String>,
    pub commands_deny: Option<String>,
    pub filesystem_allow: Option<String>,
    pub filesystem_deny: Option<String>,
    pub network_allow: Option<String>,
    pub network_deny: Option<String>,
    pub environment_allow: Option<String>,
    pub environment_deny: Option<String>,
    pub signals_allow: Option<String>,
    pub signals_deny: Option<String>,
    pub syscalls_allow: Option<String>,
    pub syscalls_deny: Option<String>,
    pub users_allow: Option<String>,
    pub users_deny: Option<String>,
    pub devices_allow: Option<String>,
    pub devices_deny: Option<String>,
    pub ipc_services_allow: Option<String>,
    pub ipc_services_deny: Option<String>,
    pub dns_allow: Option<String>,
    pub dns_deny: Option<String>,
    pub file_extensions_allow: Option<String>,
    pub file_extensions_deny: Option<String>,
    pub runtimes_allow: Option<String>,
    pub runtimes_deny: Option<String>,
    pub clipboard_allow: Option<String>,
    pub clipboard_deny: Option<String>,
}

impl AclPathsConfig {
    pub fn merge(self, other: Self) -> Self {
        Self {
            directories: merge_scalar(self.directories, other.directories),
            commands_allow: merge_scalar(self.commands_allow, other.commands_allow),
            commands_deny: merge_scalar(self.commands_deny, other.commands_deny),
            filesystem_allow: merge_scalar(self.filesystem_allow, other.filesystem_allow),
            filesystem_deny: merge_scalar(self.filesystem_deny, other.filesystem_deny),
            network_allow: merge_scalar(self.network_allow, other.network_allow),
            network_deny: merge_scalar(self.network_deny, other.network_deny),
            environment_allow: merge_scalar(self.environment_allow, other.environment_allow),
            environment_deny: merge_scalar(self.environment_deny, other.environment_deny),
            signals_allow: merge_scalar(self.signals_allow, other.signals_allow),
            signals_deny: merge_scalar(self.signals_deny, other.signals_deny),
            syscalls_allow: merge_scalar(self.syscalls_allow, other.syscalls_allow),
            syscalls_deny: merge_scalar(self.syscalls_deny, other.syscalls_deny),
            users_allow: merge_scalar(self.users_allow, other.users_allow),
            users_deny: merge_scalar(self.users_deny, other.users_deny),
            devices_allow: merge_scalar(self.devices_allow, other.devices_allow),
            devices_deny: merge_scalar(self.devices_deny, other.devices_deny),
            ipc_services_allow: merge_scalar(self.ipc_services_allow, other.ipc_services_allow),
            ipc_services_deny: merge_scalar(self.ipc_services_deny, other.ipc_services_deny),
            dns_allow: merge_scalar(self.dns_allow, other.dns_allow),
            dns_deny: merge_scalar(self.dns_deny, other.dns_deny),
            file_extensions_allow: merge_scalar(
                self.file_extensions_allow,
                other.file_extensions_allow,
            ),
            file_extensions_deny: merge_scalar(
                self.file_extensions_deny,
                other.file_extensions_deny,
            ),
            runtimes_allow: merge_scalar(self.runtimes_allow, other.runtimes_allow),
            runtimes_deny: merge_scalar(self.runtimes_deny, other.runtimes_deny),
            clipboard_allow: merge_scalar(self.clipboard_allow, other.clipboard_allow),
            clipboard_deny: merge_scalar(self.clipboard_deny, other.clipboard_deny),
        }
    }
}

fn merge_scalar<T>(base: Option<T>, over: Option<T>) -> Option<T> {
    over.or(base)
}
