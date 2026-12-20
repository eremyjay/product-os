use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ClipboardConfig {
    pub read: Option<bool>,
    pub write: Option<bool>,
}

impl ClipboardConfig {
    pub fn merge(self, other: Self) -> Self {
        Self {
            read: merge_scalar(self.read, other.read),
            write: merge_scalar(self.write, other.write),
        }
    }
}

fn merge_scalar(a: Option<bool>, b: Option<bool>) -> Option<bool> {
    b.or(a)
}
