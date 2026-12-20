use serde::{Deserialize, Serialize};

use crate::acl::AclDefault;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvOverride {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EnvironmentConfig {
    pub default: Option<AclDefault>,
    pub allow: Option<Vec<String>>,
    pub deny: Option<Vec<String>>,
    pub set: Option<Vec<EnvOverride>>,
}

impl EnvironmentConfig {
    pub fn merge(self, other: Self) -> Self {
        Self {
            default: merge_scalar(self.default, other.default),
            allow: concat_opt_vecs(self.allow, other.allow),
            deny: concat_opt_vecs(self.deny, other.deny),
            set: concat_opt_vecs(self.set, other.set),
        }
    }
}

fn merge_scalar<T>(base: Option<T>, over: Option<T>) -> Option<T> {
    over.or(base)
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
