use crate::config::RuleConfig;
use crate::error::SandboxError;

#[derive(Debug, Clone)]
pub enum Verdict {
    Allow,
    Deny,
    Prompt(String),
}

#[derive(Debug, Clone)]
pub enum CommandPattern {
    Exact(String),
    Glob(glob::Pattern),
    Regex(regex::Regex),
}

#[derive(Debug, Clone)]
pub enum ArgPattern {
    Any,
    Exact(String),
    Glob(glob::Pattern),
    Regex(regex::Regex),
}

#[derive(Debug, Clone)]
pub struct Rule {
    pub command_pattern: CommandPattern,
    pub arg_patterns: Vec<ArgPattern>,
    pub verdict: Verdict,
}

impl Rule {
    pub fn from_config(config: &RuleConfig, verdict: Verdict) -> Result<Self, SandboxError> {
        let command_pattern = parse_command_pattern(&config.command)?;

        let arg_patterns = match &config.args {
            Some(args) => args
                .iter()
                .map(|a| parse_arg_pattern(a))
                .collect::<Result<Vec<_>, _>>()?,
            None => Vec::new(),
        };

        Ok(Rule {
            command_pattern,
            arg_patterns,
            verdict,
        })
    }
}

fn parse_command_pattern(s: &str) -> Result<CommandPattern, SandboxError> {
    if s.starts_with('/') && s.ends_with('/') && s.len() > 2 {
        let inner = &s[1..s.len() - 1];
        let re = regex::Regex::new(inner)
            .map_err(|e| SandboxError::Policy(format!("invalid regex '{inner}': {e}")))?;
        Ok(CommandPattern::Regex(re))
    } else if s.contains('*') || s.contains('?') || s.contains('[') {
        let pat = glob::Pattern::new(s)
            .map_err(|e| SandboxError::Policy(format!("invalid glob '{s}': {e}")))?;
        Ok(CommandPattern::Glob(pat))
    } else {
        Ok(CommandPattern::Exact(s.to_string()))
    }
}

fn parse_arg_pattern(s: &str) -> Result<ArgPattern, SandboxError> {
    if s == "*" {
        return Ok(ArgPattern::Any);
    }

    if s.starts_with('/') && s.ends_with('/') && s.len() > 2 {
        let inner = &s[1..s.len() - 1];
        let re = regex::Regex::new(inner)
            .map_err(|e| SandboxError::Policy(format!("invalid regex '{inner}': {e}")))?;
        Ok(ArgPattern::Regex(re))
    } else if s.contains('*') || s.contains('?') || s.contains('[') {
        let pat = glob::Pattern::new(s)
            .map_err(|e| SandboxError::Policy(format!("invalid glob '{s}': {e}")))?;
        Ok(ArgPattern::Glob(pat))
    } else {
        Ok(ArgPattern::Exact(s.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::RuleConfig;

    #[test]
    fn parse_exact_command() {
        let rc = RuleConfig {
            command: "git".to_string(),
            args: None,
            message: None,
        };
        let rule = Rule::from_config(&rc, Verdict::Allow).unwrap();
        assert!(matches!(rule.command_pattern, CommandPattern::Exact(ref s) if s == "git"));
    }

    #[test]
    fn parse_glob_command() {
        let rc = RuleConfig {
            command: "cargo-*".to_string(),
            args: None,
            message: None,
        };
        let rule = Rule::from_config(&rc, Verdict::Allow).unwrap();
        assert!(matches!(rule.command_pattern, CommandPattern::Glob(_)));
    }

    #[test]
    fn parse_regex_command() {
        let rc = RuleConfig {
            command: "/^cargo-.*/".to_string(),
            args: None,
            message: None,
        };
        let rule = Rule::from_config(&rc, Verdict::Allow).unwrap();
        assert!(matches!(rule.command_pattern, CommandPattern::Regex(_)));
    }

    #[test]
    fn parse_bare_star_arg_becomes_any() {
        let rc = RuleConfig {
            command: "rm".to_string(),
            args: Some(vec!["*".to_string()]),
            message: None,
        };
        let rule = Rule::from_config(&rc, Verdict::Deny).unwrap();
        assert!(matches!(rule.arg_patterns[0], ArgPattern::Any));
    }

    #[test]
    fn parse_glob_arg() {
        let rc = RuleConfig {
            command: "cat".to_string(),
            args: Some(vec!["*.txt".to_string()]),
            message: None,
        };
        let rule = Rule::from_config(&rc, Verdict::Allow).unwrap();
        assert!(matches!(rule.arg_patterns[0], ArgPattern::Glob(_)));
    }

    #[test]
    fn parse_regex_arg() {
        let rc = RuleConfig {
            command: "grep".to_string(),
            args: Some(vec!["/^--color$/".to_string()]),
            message: None,
        };
        let rule = Rule::from_config(&rc, Verdict::Allow).unwrap();
        assert!(matches!(rule.arg_patterns[0], ArgPattern::Regex(_)));
    }

    #[test]
    fn parse_exact_arg() {
        let rc = RuleConfig {
            command: "rm".to_string(),
            args: Some(vec!["-rf".to_string()]),
            message: None,
        };
        let rule = Rule::from_config(&rc, Verdict::Deny).unwrap();
        assert!(matches!(rule.arg_patterns[0], ArgPattern::Exact(ref s) if s == "-rf"));
    }

    #[test]
    fn invalid_regex_returns_error() {
        let rc = RuleConfig {
            command: "/[invalid/".to_string(),
            args: None,
            message: None,
        };
        assert!(Rule::from_config(&rc, Verdict::Deny).is_err());
    }

    #[test]
    fn no_args_produces_empty_patterns() {
        let rc = RuleConfig {
            command: "ls".to_string(),
            args: None,
            message: None,
        };
        let rule = Rule::from_config(&rc, Verdict::Allow).unwrap();
        assert!(rule.arg_patterns.is_empty());
    }
}
