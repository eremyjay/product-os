use serde::{Deserialize, Serialize};

use super::AclDefault;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DnsDomainConfig {
    pub allow: Option<Vec<String>>,
    pub deny: Option<Vec<String>>,
    pub default: Option<AclDefault>,
}

impl DnsDomainConfig {
    pub fn merge(self, other: Self) -> Self {
        Self {
            allow: concat_opt_vecs(self.allow, other.allow),
            deny: concat_opt_vecs(self.deny, other.deny),
            default: merge_scalar(self.default, other.default),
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

fn merge_scalar<T>(a: Option<T>, b: Option<T>) -> Option<T> {
    b.or(a)
}
