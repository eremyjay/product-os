use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct UserGroupConfig {
    pub allowed_uids: Option<Vec<u32>>,
    pub denied_uids: Option<Vec<u32>>,
    pub allowed_gids: Option<Vec<u32>>,
    pub denied_gids: Option<Vec<u32>>,
    pub deny_setuid: Option<bool>,
    pub deny_setgid: Option<bool>,
}

impl UserGroupConfig {
    pub fn merge(self, other: Self) -> Self {
        Self {
            allowed_uids: concat_opt_vecs(self.allowed_uids, other.allowed_uids),
            denied_uids: concat_opt_vecs(self.denied_uids, other.denied_uids),
            allowed_gids: concat_opt_vecs(self.allowed_gids, other.allowed_gids),
            denied_gids: concat_opt_vecs(self.denied_gids, other.denied_gids),
            deny_setuid: merge_scalar(self.deny_setuid, other.deny_setuid),
            deny_setgid: merge_scalar(self.deny_setgid, other.deny_setgid),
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
