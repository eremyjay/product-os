pub mod matcher;
pub mod rules;

pub use rules::{ArgPattern, CommandPattern, Rule, Verdict};

use crate::config::PolicyConfig;
use crate::error::{Result, SandboxError};

pub struct PolicyEngine {
    deny_rules: Vec<Rule>,
    prompt_rules: Vec<Rule>,
    allow_rules: Vec<Rule>,
    default_verdict: Verdict,
}

impl PolicyEngine {
    pub fn from_config(config: &PolicyConfig) -> Result<Self> {
        let mut deny_rules = Vec::new();
        let mut prompt_rules = Vec::new();
        let mut allow_rules = Vec::new();

        if let Some(ref rules) = config.deny {
            for rc in rules {
                deny_rules.push(Rule::from_config(rc, Verdict::Deny)?);
            }
        }

        if let Some(ref rules) = config.prompt {
            for rc in rules {
                let message = rc
                    .message
                    .clone()
                    .unwrap_or_else(|| format!("Command '{}' requires approval", rc.command));
                prompt_rules.push(Rule::from_config(rc, Verdict::Prompt(message))?);
            }
        }

        if let Some(ref rules) = config.allow {
            for rc in rules {
                allow_rules.push(Rule::from_config(rc, Verdict::Allow)?);
            }
        }

        let default_verdict = match config.default.as_deref() {
            Some("allow") => Verdict::Allow,
            Some("prompt") => Verdict::Prompt("Command not in policy".to_string()),
            Some("deny") | None => Verdict::Deny,
            Some(other) => {
                return Err(SandboxError::ConfigValidation(format!(
                    "invalid default policy '{other}', expected allow/deny/prompt"
                )));
            }
        };

        Ok(PolicyEngine {
            deny_rules,
            prompt_rules,
            allow_rules,
            default_verdict,
        })
    }

    pub fn evaluate(&self, command: &str, args: &[&str]) -> Verdict {
        for rule in &self.deny_rules {
            if rule.matches(command, args) {
                return Verdict::Deny;
            }
        }

        for rule in &self.prompt_rules {
            if rule.matches(command, args) {
                return rule.verdict.clone();
            }
        }

        for rule in &self.allow_rules {
            if rule.matches(command, args) {
                return Verdict::Allow;
            }
        }

        self.default_verdict.clone()
    }

    /// Whether an explicit deny rule matches. This intentionally excludes the
    /// default verdict so callers can safely check resolved executable aliases
    /// without turning a bare-name allow rule into a default-deny result.
    pub fn has_deny_match(&self, command: &str, args: &[&str]) -> bool {
        self.deny_rules
            .iter()
            .any(|rule| rule.matches(command, args))
    }

    pub fn add_rule(&mut self, rule: Rule) {
        match &rule.verdict {
            Verdict::Deny => self.deny_rules.push(rule),
            Verdict::Prompt(_) => self.prompt_rules.push(rule),
            Verdict::Allow => self.allow_rules.push(rule),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{PolicyConfig, RuleConfig};

    fn make_rule_config(command: &str) -> RuleConfig {
        RuleConfig {
            command: command.to_string(),
            args: None,
            message: None,
        }
    }

    fn make_rule_config_with_msg(command: &str, msg: &str) -> RuleConfig {
        RuleConfig {
            command: command.to_string(),
            args: None,
            message: Some(msg.to_string()),
        }
    }

    #[test]
    fn deny_takes_priority_over_allow() {
        let config = PolicyConfig {
            default: Some("allow".to_string()),
            deny: Some(vec![make_rule_config("rm")]),
            allow: Some(vec![make_rule_config("rm")]),
            prompt: None,
        };

        let engine = PolicyEngine::from_config(&config).unwrap();
        assert!(matches!(engine.evaluate("rm", &[]), Verdict::Deny));
    }

    #[test]
    fn prompt_takes_priority_over_allow() {
        let config = PolicyConfig {
            default: Some("deny".to_string()),
            deny: None,
            allow: Some(vec![make_rule_config("git")]),
            prompt: Some(vec![make_rule_config_with_msg("git", "approve git?")]),
        };

        let engine = PolicyEngine::from_config(&config).unwrap();
        assert!(matches!(
            engine.evaluate("git", &["push"]),
            Verdict::Prompt(_)
        ));
    }

    #[test]
    fn deny_takes_priority_over_prompt() {
        let config = PolicyConfig {
            default: Some("allow".to_string()),
            deny: Some(vec![make_rule_config("curl")]),
            allow: None,
            prompt: Some(vec![make_rule_config_with_msg("curl", "allow curl?")]),
        };

        let engine = PolicyEngine::from_config(&config).unwrap();
        assert!(matches!(engine.evaluate("curl", &[]), Verdict::Deny));
    }

    #[test]
    fn default_verdict_used_when_no_rules_match() {
        let config = PolicyConfig {
            default: Some("allow".to_string()),
            deny: Some(vec![make_rule_config("rm")]),
            allow: None,
            prompt: None,
        };

        let engine = PolicyEngine::from_config(&config).unwrap();
        assert!(matches!(engine.evaluate("ls", &[]), Verdict::Allow));
    }

    #[test]
    fn default_verdict_deny_when_unset() {
        let config = PolicyConfig {
            default: None,
            deny: None,
            allow: None,
            prompt: None,
        };

        let engine = PolicyEngine::from_config(&config).unwrap();
        assert!(matches!(engine.evaluate("anything", &[]), Verdict::Deny));
    }

    #[test]
    fn from_config_categorizes_rules() {
        let config = PolicyConfig {
            default: Some("deny".to_string()),
            deny: Some(vec![make_rule_config("rm"), make_rule_config("shutdown")]),
            allow: Some(vec![make_rule_config("ls"), make_rule_config("cat")]),
            prompt: Some(vec![make_rule_config_with_msg("git", "approve?")]),
        };

        let engine = PolicyEngine::from_config(&config).unwrap();
        assert_eq!(engine.deny_rules.len(), 2);
        assert_eq!(engine.allow_rules.len(), 2);
        assert_eq!(engine.prompt_rules.len(), 1);
    }

    #[test]
    fn from_config_rejects_invalid_default() {
        let config = PolicyConfig {
            default: Some("yolo".to_string()),
            deny: None,
            allow: None,
            prompt: None,
        };

        let result = PolicyEngine::from_config(&config);
        assert!(result.is_err());
    }

    #[test]
    fn allow_rule_matches() {
        let config = PolicyConfig {
            default: Some("deny".to_string()),
            deny: None,
            allow: Some(vec![make_rule_config("ls")]),
            prompt: None,
        };

        let engine = PolicyEngine::from_config(&config).unwrap();
        assert!(matches!(engine.evaluate("ls", &["-la"]), Verdict::Allow));
        assert!(matches!(engine.evaluate("cat", &["file"]), Verdict::Deny));
    }

    #[test]
    fn add_rule_places_in_correct_list() {
        let config = PolicyConfig {
            default: Some("deny".to_string()),
            deny: None,
            allow: None,
            prompt: None,
        };

        let mut engine = PolicyEngine::from_config(&config).unwrap();
        assert_eq!(engine.allow_rules.len(), 0);

        engine.add_rule(Rule::from_config(&make_rule_config("echo"), Verdict::Allow).unwrap());
        assert_eq!(engine.allow_rules.len(), 1);
        assert!(matches!(engine.evaluate("echo", &["hi"]), Verdict::Allow));
    }

    #[test]
    fn prompt_message_preserved() {
        let config = PolicyConfig {
            default: Some("deny".to_string()),
            deny: None,
            allow: None,
            prompt: Some(vec![make_rule_config_with_msg("docker", "allow docker?")]),
        };

        let engine = PolicyEngine::from_config(&config).unwrap();
        match engine.evaluate("docker", &["run"]) {
            Verdict::Prompt(msg) => assert_eq!(msg, "allow docker?"),
            other => panic!("expected Prompt, got {:?}", other),
        }
    }

    #[test]
    fn prompt_default_message_when_none() {
        let config = PolicyConfig {
            default: Some("deny".to_string()),
            deny: None,
            allow: None,
            prompt: Some(vec![make_rule_config("docker")]),
        };

        let engine = PolicyEngine::from_config(&config).unwrap();
        match engine.evaluate("docker", &[]) {
            Verdict::Prompt(msg) => assert!(msg.contains("docker")),
            other => panic!("expected Prompt, got {:?}", other),
        }
    }
}
