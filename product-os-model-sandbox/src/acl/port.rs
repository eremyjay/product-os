use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PortRange {
    Single(u16),
    Range { from: u16, to: u16 },
}

impl PortRange {
    pub fn contains(&self, port: u16) -> bool {
        match self {
            PortRange::Single(p) => *p == port,
            PortRange::Range { from, to } => port >= *from && port <= *to,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PortAcl {
    pub allow: Option<Vec<PortRange>>,
    pub deny: Option<Vec<PortRange>>,
}

impl PortAcl {
    pub fn merge(self, other: Self) -> Self {
        Self {
            allow: concat_opt_vecs(self.allow, other.allow),
            deny: concat_opt_vecs(self.deny, other.deny),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortVerdict {
    Allow,
    Deny,
    DefaultDeny,
}

pub struct PortAclEvaluator {
    allow: Vec<PortRange>,
    deny: Vec<PortRange>,
}

impl PortAclEvaluator {
    pub fn new(acl: &PortAcl) -> Self {
        Self {
            allow: acl.allow.clone().unwrap_or_default(),
            deny: acl.deny.clone().unwrap_or_default(),
        }
    }

    pub fn evaluate(&self, port: u16) -> PortVerdict {
        for range in &self.deny {
            if range.contains(port) {
                return PortVerdict::Deny;
            }
        }
        for range in &self.allow {
            if range.contains(port) {
                return PortVerdict::Allow;
            }
        }
        PortVerdict::DefaultDeny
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
