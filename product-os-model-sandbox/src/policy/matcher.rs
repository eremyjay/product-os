use super::rules::{ArgPattern, CommandPattern, Rule};

impl CommandPattern {
    pub fn matches(&self, command: &str) -> bool {
        match self {
            CommandPattern::Exact(s) => s == command,
            CommandPattern::Glob(pat) => pat.matches(command),
            CommandPattern::Regex(re) => re.is_match(command),
        }
    }
}

impl ArgPattern {
    pub fn matches(&self, arg: &str) -> bool {
        match self {
            ArgPattern::Any => true,
            ArgPattern::Exact(s) => s == arg,
            ArgPattern::Glob(pat) => pat.matches(arg),
            ArgPattern::Regex(re) => re.is_match(arg),
        }
    }
}

impl Rule {
    /// A rule matches if the command matches and all positional arg patterns
    /// match their corresponding arguments. If the rule has no arg patterns,
    /// it matches regardless of what args are passed.
    pub fn matches(&self, command: &str, args: &[&str]) -> bool {
        if !self.command_pattern.matches(command) {
            return false;
        }

        if self.arg_patterns.is_empty() {
            return true;
        }

        for (i, pattern) in self.arg_patterns.iter().enumerate() {
            match args.get(i) {
                Some(arg) => {
                    if !pattern.matches(arg) {
                        return false;
                    }
                }
                None => return false,
            }
        }

        true
    }
}

#[cfg(test)]
mod tests {
    use crate::policy::rules::{ArgPattern, CommandPattern, Rule, Verdict};

    // -- CommandPattern tests --

    #[test]
    fn exact_command_matches_exact_string() {
        let pat = CommandPattern::Exact("git".to_string());
        assert!(pat.matches("git"));
    }

    #[test]
    fn exact_command_rejects_different_string() {
        let pat = CommandPattern::Exact("git".to_string());
        assert!(!pat.matches("tig"));
        assert!(!pat.matches("gitk"));
    }

    #[test]
    fn glob_command_matches_variants() {
        let pat = CommandPattern::Glob(glob::Pattern::new("git*").unwrap());
        assert!(pat.matches("git"));
        assert!(pat.matches("gitk"));
        assert!(pat.matches("git-rebase"));
    }

    #[test]
    fn glob_command_rejects_non_matching() {
        let pat = CommandPattern::Glob(glob::Pattern::new("git*").unwrap());
        assert!(!pat.matches("tig"));
    }

    #[test]
    fn regex_command_matches() {
        let pat = CommandPattern::Regex(regex::Regex::new("^cargo-.*").unwrap());
        assert!(pat.matches("cargo-build"));
        assert!(pat.matches("cargo-test"));
    }

    #[test]
    fn regex_command_rejects_non_matching() {
        let pat = CommandPattern::Regex(regex::Regex::new("^cargo-.*").unwrap());
        assert!(!pat.matches("cargo"));
    }

    // -- ArgPattern tests --

    #[test]
    fn arg_any_matches_anything() {
        assert!(ArgPattern::Any.matches("anything"));
        assert!(ArgPattern::Any.matches(""));
    }

    #[test]
    fn arg_exact_matches_only_that_string() {
        let pat = ArgPattern::Exact("-rf".to_string());
        assert!(pat.matches("-rf"));
        assert!(!pat.matches("-r"));
    }

    #[test]
    fn arg_glob_matches() {
        let pat = ArgPattern::Glob(glob::Pattern::new("*.txt").unwrap());
        assert!(pat.matches("file.txt"));
        assert!(!pat.matches("file.rs"));
    }

    #[test]
    fn arg_regex_matches() {
        let pat = ArgPattern::Regex(regex::Regex::new("^--verbose$").unwrap());
        assert!(pat.matches("--verbose"));
        assert!(!pat.matches("--verb"));
    }

    // -- Rule matching tests --

    #[test]
    fn rule_no_arg_patterns_matches_any_args() {
        let rule = Rule {
            command_pattern: CommandPattern::Exact("ls".to_string()),
            arg_patterns: vec![],
            verdict: Verdict::Allow,
        };
        assert!(rule.matches("ls", &[]));
        assert!(rule.matches("ls", &["-la"]));
        assert!(rule.matches("ls", &["-la", "/tmp"]));
    }

    #[test]
    fn rule_positional_arg_patterns_match() {
        let rule = Rule {
            command_pattern: CommandPattern::Exact("rm".to_string()),
            arg_patterns: vec![ArgPattern::Exact("-rf".to_string()), ArgPattern::Any],
            verdict: Verdict::Deny,
        };
        assert!(rule.matches("rm", &["-rf", "/"]));
        assert!(rule.matches("rm", &["-rf", "/home"]));
        assert!(!rule.matches("rm", &["file.txt"]));
    }

    #[test]
    fn rule_rejects_when_fewer_args_than_patterns() {
        let rule = Rule {
            command_pattern: CommandPattern::Exact("rm".to_string()),
            arg_patterns: vec![ArgPattern::Exact("-rf".to_string()), ArgPattern::Any],
            verdict: Verdict::Deny,
        };
        assert!(!rule.matches("rm", &["-rf"]));
        assert!(!rule.matches("rm", &[]));
    }

    #[test]
    fn rule_extra_args_beyond_patterns_are_ignored() {
        let rule = Rule {
            command_pattern: CommandPattern::Exact("rm".to_string()),
            arg_patterns: vec![ArgPattern::Exact("-rf".to_string())],
            verdict: Verdict::Deny,
        };
        assert!(rule.matches("rm", &["-rf", "/", "--no-preserve-root"]));
    }

    #[test]
    fn rule_command_mismatch_never_matches() {
        let rule = Rule {
            command_pattern: CommandPattern::Exact("rm".to_string()),
            arg_patterns: vec![],
            verdict: Verdict::Deny,
        };
        assert!(!rule.matches("ls", &[]));
    }
}
