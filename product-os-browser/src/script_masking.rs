//! Identifier masking for injected automation scripts and runtime eval snippets.

use std::collections::{HashMap, HashSet};

use regex::Regex;

/// Matches automation globals/functions: `___` + JS identifier characters.
pub fn automation_identifier_pattern() -> &'static str {
    r"___[a-zA-Z][a-zA-Z0-9_]*"
}

/// Discover every `___`-prefixed identifier token in script source.
pub fn discover_automation_identifiers(script: &str) -> Vec<String> {
    let re =
        Regex::new(automation_identifier_pattern()).expect("valid automation identifier regex");
    let mut found: HashSet<String> = HashSet::new();
    for m in re.find_iter(script) {
        found.insert(m.as_str().to_string());
    }
    let mut ids: Vec<String> = found.into_iter().collect();
    ids.sort_by_key(|id| std::cmp::Reverse(id.len()));
    ids
}

/// Replace canonical automation identifiers with masked values (longest-first).
pub fn apply_identifier_masking(map: &HashMap<String, String>, script: &str) -> String {
    if map.is_empty() {
        return script.to_string();
    }
    let mut identifiers: Vec<String> = map.keys().cloned().collect();
    identifiers.sort_by_key(|id| std::cmp::Reverse(id.len()));

    let mut out = script.to_string();
    for id in identifiers {
        let Some(masked) = map.get(&id) else {
            continue;
        };
        if masked == &id {
            continue;
        }
        out = out.replace(id.as_str(), masked.as_str());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_map() -> HashMap<String, String> {
        HashMap::from([
            ("___socket".to_string(), "aBcDeFg".to_string()),
            ("___socket_send".to_string(), "hIjKlMnOpQ".to_string()),
            ("___pageSnapshot".to_string(), "pageSnapMasked".to_string()),
            ("___channel_port1".to_string(), "portOneMasked".to_string()),
            ("___pos_scroll_by".to_string(), "scrollMasked".to_string()),
        ])
    }

    #[test]
    fn discovers_mixed_case_and_digit_suffixes() {
        let script = "window.___pageSnapshot(); var ___channel_port1 = 1;";
        let ids = discover_automation_identifiers(script);
        assert!(ids.contains(&"___pageSnapshot".to_string()));
        assert!(ids.contains(&"___channel_port1".to_string()));
    }

    #[test]
    fn apply_masks_longest_first() {
        let map = sample_map();
        let script = "___socket_send(___socket);";
        let masked = apply_identifier_masking(&map, script);
        assert_eq!(masked, "hIjKlMnOpQ(aBcDeFg);");
    }

    #[test]
    fn apply_masks_page_snapshot_and_channel_port() {
        let map = sample_map();
        let script = "window.___pageSnapshot(); ___channel_port1.postMessage();";
        let masked = apply_identifier_masking(&map, script);
        assert!(!masked.contains("___pageSnapshot"));
        assert!(!masked.contains("___channel_port1"));
        assert!(masked.contains("pageSnapMasked"));
        assert!(masked.contains("portOneMasked"));
    }

    #[test]
    fn apply_masks_runtime_helper_in_eval_snippet() {
        let map = sample_map();
        let script = r#"(function(){ return ___pos_scroll_by({ "deltaY": 100 }); })()"#;
        let masked = apply_identifier_masking(&map, script);
        assert!(masked.contains("scrollMasked"));
        assert!(!masked.contains("___pos_scroll_by"));
    }
}
