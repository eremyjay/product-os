pub mod clipboard;
pub mod device;
pub mod dns;
pub mod file_ext;
pub mod ipc_services;
pub mod loader;
pub mod port;
pub mod runtime;
pub mod signals;
pub mod syscall;
pub mod user_group;

use crate::error::{Result, SandboxError};
use chrono::{Datelike, FixedOffset, NaiveTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AclDefault {
    Allow,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Weekday {
    fn to_chrono(self) -> chrono::Weekday {
        match self {
            Weekday::Mon => chrono::Weekday::Mon,
            Weekday::Tue => chrono::Weekday::Tue,
            Weekday::Wed => chrono::Weekday::Wed,
            Weekday::Thu => chrono::Weekday::Thu,
            Weekday::Fri => chrono::Weekday::Fri,
            Weekday::Sat => chrono::Weekday::Sat,
            Weekday::Sun => chrono::Weekday::Sun,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveHours {
    pub days: Vec<Weekday>,
    pub start_time: NaiveTime,
    pub end_time: NaiveTime,
    #[serde(default, rename = "timezone")]
    pub timezone_offset_seconds: i32,
}

impl ActiveHours {
    pub fn is_active(&self) -> bool {
        let offset = FixedOffset::east_opt(self.timezone_offset_seconds)
            .unwrap_or_else(|| FixedOffset::east_opt(0).expect("UTC offset is valid"));
        let now = Utc::now().with_timezone(&offset);
        let current_weekday = now.weekday();
        let current_time = now.time();

        let weekday_ok = self.days.iter().any(|d| d.to_chrono() == current_weekday);
        if !weekday_ok {
            return false;
        }

        current_time >= self.start_time && current_time <= self.end_time
    }
}

#[derive(Debug, Clone)]
pub enum Pattern {
    Exact(String),
    Glob(glob::Pattern),
    Regex(regex::Regex),
}

impl Pattern {
    pub fn matches(&self, target: &str) -> bool {
        match self {
            Pattern::Exact(s) => s == target,
            Pattern::Glob(pat) => pat.matches(target),
            Pattern::Regex(re) => re.is_match(target),
        }
    }
}

pub fn parse_pattern(s: &str) -> Result<Pattern> {
    if s.starts_with('/') && s.ends_with('/') && s.len() > 2 {
        let inner = &s[1..s.len() - 1];
        let re = regex::Regex::new(inner)
            .map_err(|e| SandboxError::Policy(format!("invalid regex '{inner}': {e}")))?;
        Ok(Pattern::Regex(re))
    } else if s.contains('*') || s.contains('?') || s.contains('[') {
        let pat = glob::Pattern::new(s)
            .map_err(|e| SandboxError::Policy(format!("invalid glob '{s}': {e}")))?;
        Ok(Pattern::Glob(pat))
    } else {
        Ok(Pattern::Exact(s.to_string()))
    }
}

#[derive(Debug, Clone)]
pub struct AclRule {
    pub pattern: Pattern,
    pub expires: Option<chrono::DateTime<Utc>>,
    pub active_hours: Option<ActiveHours>,
    pub source_file: Option<String>,
}

impl AclRule {
    fn is_applicable(&self) -> bool {
        if let Some(expires) = self.expires
            && Utc::now() > expires
        {
            return false;
        }
        if let Some(ref ah) = self.active_hours
            && !ah.is_active()
        {
            return false;
        }
        true
    }
}

#[derive(Debug, Clone)]
pub enum AclVerdict {
    Allow { matched_rule: String },
    Deny { matched_rule: String },
    DefaultDeny,
}

#[derive(Debug, Clone)]
pub struct AclEvaluator {
    pub allow_patterns: Vec<AclRule>,
    pub deny_patterns: Vec<AclRule>,
}

impl AclEvaluator {
    pub fn evaluate(&self, target: &str) -> AclVerdict {
        for rule in &self.deny_patterns {
            if rule.is_applicable() && rule.pattern.matches(target) {
                return AclVerdict::Deny {
                    matched_rule: rule
                        .source_file
                        .clone()
                        .unwrap_or_else(|| format!("{:?}", rule.pattern)),
                };
            }
        }
        for rule in &self.allow_patterns {
            if rule.is_applicable() && rule.pattern.matches(target) {
                return AclVerdict::Allow {
                    matched_rule: rule
                        .source_file
                        .clone()
                        .unwrap_or_else(|| format!("{:?}", rule.pattern)),
                };
            }
        }
        AclVerdict::DefaultDeny
    }

    /// Evaluate a filesystem path, resolving symlinks and checking both the
    /// original and canonical paths. If either matches a deny rule, the
    /// access is blocked.
    pub fn evaluate_path(&self, path: &str, resolve_symlinks: bool) -> AclVerdict {
        let original = self.evaluate(path);
        if matches!(original, AclVerdict::Deny { .. }) {
            return original;
        }

        if resolve_symlinks && let Ok(canonical) = std::fs::canonicalize(path) {
            let canonical_str = canonical.to_string_lossy();
            if canonical_str != path {
                let canonical_verdict = self.evaluate(&canonical_str);
                if matches!(canonical_verdict, AclVerdict::Deny { .. }) {
                    return canonical_verdict;
                }
                if matches!(original, AclVerdict::DefaultDeny)
                    && matches!(canonical_verdict, AclVerdict::Allow { .. })
                {
                    return canonical_verdict;
                }
            }
        }

        original
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AccessControlList {
    pub allow: Option<Vec<String>>,
    pub deny: Option<Vec<String>>,
    pub default: Option<AclDefault>,
}

impl AccessControlList {
    pub fn merge(self, other: Self) -> Self {
        Self {
            allow: concat_opt_vecs(self.allow, other.allow),
            deny: concat_opt_vecs(self.deny, other.deny),
            default: other.default.or(self.default),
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

#[cfg(test)]
mod tests;
