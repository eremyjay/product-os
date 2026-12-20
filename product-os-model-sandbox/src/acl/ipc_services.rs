use serde::{Deserialize, Serialize};

use super::AccessControlList;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct IpcServiceConfig {
    pub mach_services: Option<AccessControlList>,
    pub dbus_services: Option<AccessControlList>,
}

impl IpcServiceConfig {
    pub fn merge(self, other: Self) -> Self {
        Self {
            mach_services: merge_acl(self.mach_services, other.mach_services),
            dbus_services: merge_acl(self.dbus_services, other.dbus_services),
        }
    }
}

fn merge_acl(
    base: Option<AccessControlList>,
    over: Option<AccessControlList>,
) -> Option<AccessControlList> {
    match (base, over) {
        (Some(b), Some(o)) => Some(b.merge(o)),
        (None, o @ Some(_)) => o,
        (b, None) => b,
    }
}
