//! Argument normalization helpers (camelCase / snake_case).

use serde_json::{Map, Value};

/// First matching string arg from alias list.
pub fn arg_str(args: &Map<String, Value>, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(v) = args.get(*key).and_then(|v| v.as_str()) {
            let s = v.trim();
            if !s.is_empty() {
                return Some(s.to_string());
            }
        }
    }
    None
}

/// First matching boolean arg from alias list.
pub fn arg_bool(args: &Map<String, Value>, keys: &[&str]) -> Option<bool> {
    for key in keys {
        if let Some(v) = args.get(*key).and_then(|v| v.as_bool()) {
            return Some(v);
        }
    }
    None
}

/// First matching unsigned-integer arg from alias list.
pub fn arg_u64(args: &Map<String, Value>, keys: &[&str]) -> Option<u64> {
    for key in keys {
        if let Some(v) = args.get(*key) {
            if let Some(n) = v.as_u64() {
                return Some(n);
            }
            if let Some(n) = v.as_i64() {
                if n >= 0 {
                    return Some(n as u64);
                }
            }
        }
    }
    None
}
