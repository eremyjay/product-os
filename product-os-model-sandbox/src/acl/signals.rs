use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SignalConfig {
    pub allow: Option<Vec<SignalSpec>>,
    pub deny: Option<Vec<SignalSpec>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignalSpec {
    pub signal: String,
    pub target: Option<String>,
}

impl SignalConfig {
    pub fn merge(self, other: Self) -> Self {
        Self {
            allow: concat_opt_vecs(self.allow, other.allow),
            deny: concat_opt_vecs(self.deny, other.deny),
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
