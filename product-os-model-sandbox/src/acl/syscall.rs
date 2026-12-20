use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SyscallConfig {
    pub allow: Option<Vec<String>>,
    pub deny: Option<Vec<String>>,
    pub baseline: Option<bool>,
}

impl SyscallConfig {
    pub fn baseline_enabled(&self) -> bool {
        self.baseline.unwrap_or(true)
    }

    pub fn merge(self, other: Self) -> Self {
        Self {
            allow: concat_opt_vecs(self.allow, other.allow),
            deny: concat_opt_vecs(self.deny, other.deny),
            baseline: other.baseline.or(self.baseline),
        }
    }
}

fn concat_opt_vecs<T>(a: Option<Vec<T>>, b: Option<Vec<T>>) -> Option<Vec<T>> {
    match (a, b) {
        (Some(mut a), Some(b)) => {
            a.extend(b);
            Some(a)
        }
        (None, b @ Some(_)) => b,
        (a, None) => a,
    }
}
