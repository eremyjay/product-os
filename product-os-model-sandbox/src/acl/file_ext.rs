use serde::{Deserialize, Serialize};

use super::AccessControlList;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FileExtensionConfig {
    pub read: Option<AccessControlList>,
    pub write: Option<AccessControlList>,
    pub execute: Option<AccessControlList>,
}

impl FileExtensionConfig {
    pub fn merge(self, other: Self) -> Self {
        Self {
            read: merge_acl(self.read, other.read),
            write: merge_acl(self.write, other.write),
            execute: merge_acl(self.execute, other.execute),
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
