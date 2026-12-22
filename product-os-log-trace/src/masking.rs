//! Host-configured text masking for log and trace exporters.
//!
//! The default policy passes text through unchanged. Patterns cannot guarantee
//! that all sensitive values are found. Configure and test rules for each host.

use regex::{Regex, RegexBuilder};
use std::borrow::Cow;

/// Maximum number of rules in one policy.
pub const MAX_RULES: usize = 64;

/// Maximum text size processed by a configured policy.
pub const MAX_MASKING_BYTES: usize = 64 * 1024;

/// Action applied to the selected capture group.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MaskAction {
    /// Preserve up to the specified number of Unicode characters on each side.
    /// Values too short to leave a middle are fully masked.
    Partial {
        /// Leading characters to keep.
        keep_start: usize,
        /// Trailing characters to keep.
        keep_end: usize,
        /// Replacement character.
        mask: char,
    },
    /// Replace the whole capture with `[REDACTED]`.
    Redact,
}

/// Invalid policy configuration. Errors never include pattern text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MaskError {
    /// The regular expression could not be compiled within the size limit.
    InvalidPattern,
    /// The selected capture group does not exist.
    InvalidCapture,
    /// The mask character is a control character.
    InvalidMask,
    /// The policy contains too many rules.
    TooManyRules,
}

/// A compiled rule. Rules run in order against the previous rule's output.
#[derive(Clone, Debug)]
pub struct MaskRule {
    pattern: Regex,
    field: Option<String>,
    capture: usize,
    action: MaskAction,
}

impl MaskRule {
    /// Compile a rule. Capture zero selects the whole match. A field restricts
    /// the rule to that exact field name; `None` matches all text fields.
    pub fn new(
        pattern: &str,
        field: Option<&str>,
        capture: usize,
        action: MaskAction,
    ) -> Result<Self, MaskError> {
        let pattern = RegexBuilder::new(pattern)
            .size_limit(1 << 20)
            .build()
            .map_err(|_| MaskError::InvalidPattern)?;
        if capture >= pattern.captures_len() {
            return Err(MaskError::InvalidCapture);
        }
        if matches!(action, MaskAction::Partial { mask, .. } if mask.is_control()) {
            return Err(MaskError::InvalidMask);
        }
        Ok(Self {
            pattern,
            field: field.map(str::to_owned),
            capture,
            action,
        })
    }
}

/// Immutable, reusable masking policy. The default has no rules.
#[derive(Clone, Debug, Default)]
pub struct MaskingPolicy {
    rules: Vec<MaskRule>,
}

/// Result of applying a policy, with information about changes to the text.
pub struct MaskedText<'a> {
    /// Original or transformed text.
    pub text: Cow<'a, str>,
    /// At least one partial masking action matched.
    pub masked: bool,
    /// At least one full redaction action matched.
    pub redacted: bool,
}

/// Summary of masking actions applied to exported text.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MaskingReport {
    /// At least one partial mask matched.
    pub masked: bool,
    /// At least one full replacement occurred.
    pub redacted: bool,
}

impl MaskingReport {
    /// Combine reports from multiple fields.
    pub fn merge(&mut self, other: Self) {
        self.masked |= other.masked;
        self.redacted |= other.redacted;
    }

    /// Whether any rule or size limit transformed a value.
    pub fn applied(self) -> bool {
        self.masked || self.redacted
    }
}

impl MaskingPolicy {
    /// Create a policy from compiled rules.
    pub fn new(rules: Vec<MaskRule>) -> Result<Self, MaskError> {
        if rules.len() > MAX_RULES {
            return Err(MaskError::TooManyRules);
        }
        Ok(Self { rules })
    }

    /// Transform text for a named field. Call before truncating output so a
    /// match spanning the output boundary can still be recognized.
    pub fn apply<'a>(&self, field: &str, text: &'a str) -> MaskedText<'a> {
        let mut result = MaskedText {
            text: Cow::Borrowed(text),
            masked: false,
            redacted: false,
        };
        let overflow = || MaskedText {
            text: Cow::Borrowed("[REDACTED]"),
            masked: false,
            redacted: true,
        };
        if text.len() > MAX_MASKING_BYTES
            && self
                .rules
                .iter()
                .any(|rule| rule.field.as_deref().is_none_or(|name| name == field))
        {
            return overflow();
        }
        for rule in &self.rules {
            if rule.field.as_deref().is_some_and(|name| name != field) {
                continue;
            }
            let input = result.text.as_ref();
            let mut output = String::new();
            let mut end = 0;
            for captures in rule.pattern.captures_iter(input) {
                let Some(value) = captures.get(rule.capture) else {
                    continue;
                };
                if value.is_empty() {
                    continue;
                }
                output.push_str(&input[end..value.start()]);
                match rule.action {
                    MaskAction::Redact => {
                        output.push_str("[REDACTED]");
                        result.redacted = true;
                    }
                    MaskAction::Partial {
                        keep_start,
                        keep_end,
                        mask,
                    } => {
                        let chars: Vec<char> = value.as_str().chars().collect();
                        let (start, tail) = if keep_start.saturating_add(keep_end) >= chars.len() {
                            (0, 0)
                        } else {
                            (keep_start, keep_end)
                        };
                        output.extend(chars[..start].iter());
                        output.extend(std::iter::repeat_n(
                            mask,
                            (chars.len() - start - tail).min(8),
                        ));
                        output.extend(chars[chars.len() - tail..].iter());
                        result.masked = true;
                    }
                }
                end = value.end();
                if output.len() > MAX_MASKING_BYTES {
                    return overflow();
                }
            }
            if end != 0 {
                output.push_str(&input[end..]);
                if output.len() > MAX_MASKING_BYTES {
                    return overflow();
                }
                result.text = Cow::Owned(output);
            }
        }
        result
    }
}

/// Apply the policy to string values in a JSON tree using the outer field name.
#[cfg(feature = "tracing")]
pub fn mask_json(
    policy: &MaskingPolicy,
    field: &str,
    value: &mut serde_json::Value,
) -> MaskingReport {
    let mut report = MaskingReport::default();
    match value {
        serde_json::Value::String(text) => {
            let masked = policy.apply(field, text);
            report.masked = masked.masked;
            report.redacted = masked.redacted;
            if let Cow::Owned(output) = masked.text {
                *text = output;
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                report.merge(mask_json(policy, field, item));
            }
        }
        serde_json::Value::Object(items) => {
            for item in items.values_mut() {
                report.merge(mask_json(policy, field, item));
            }
        }
        _ => {}
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_passthrough_and_rules_select_fields_and_captures() {
        let text = "email=alice@example.com and bob@example.com";
        assert_eq!(MaskingPolicy::default().apply("message", text).text, text);
        let rule = MaskRule::new(
            r"([a-z]+)@example\.com",
            Some("message"),
            1,
            MaskAction::Partial {
                keep_start: 1,
                keep_end: 1,
                mask: '*',
            },
        )
        .unwrap();
        let policy = MaskingPolicy::new(vec![rule]).unwrap();
        let result = policy.apply("message", text);
        assert_eq!(
            result.text,
            "email=a***e@example.com and b* b@example.com".replace("b* b", "b*b")
        );
        assert!(result.masked && !result.redacted);
        assert_eq!(policy.apply("other", text).text, text);
    }

    #[test]
    fn unicode_short_values_redaction_and_invalid_rules() {
        let rule = MaskRule::new(
            "[é界a]+",
            None,
            0,
            MaskAction::Partial {
                keep_start: 1,
                keep_end: 1,
                mask: '*',
            },
        )
        .unwrap();
        let policy = MaskingPolicy::new(vec![rule]).unwrap();
        assert_eq!(policy.apply("x", "é界a é").text, "é*a *");
        let policy = MaskingPolicy::new(vec![
            MaskRule::new("secret", None, 0, MaskAction::Redact).unwrap()
        ])
        .unwrap();
        let result = policy.apply("x", "secret secret");
        assert_eq!(result.text, "[REDACTED] [REDACTED]");
        assert!(result.redacted);
        assert!(matches!(
            MaskRule::new("(", None, 0, MaskAction::Redact),
            Err(MaskError::InvalidPattern)
        ));
        assert!(matches!(
            MaskRule::new("a", None, 1, MaskAction::Redact),
            Err(MaskError::InvalidCapture)
        ));
    }

    #[test]
    fn overlapping_rules_run_in_order_and_bound_processing() {
        let partial = || {
            MaskRule::new(
                "abcdef",
                Some("message"),
                0,
                MaskAction::Partial {
                    keep_start: 1,
                    keep_end: 1,
                    mask: '*',
                },
            )
            .unwrap()
        };
        let redact = || MaskRule::new(r"a\*+f", Some("message"), 0, MaskAction::Redact).unwrap();
        let policy = MaskingPolicy::new(vec![partial(), redact()]).unwrap();
        let result = policy.apply("message", "abcdef abcdef");
        assert_eq!(result.text, "[REDACTED] [REDACTED]");
        assert!(result.masked && result.redacted);
        let reversed = MaskingPolicy::new(vec![redact(), partial()]).unwrap();
        assert_eq!(reversed.apply("message", "abcdef").text, "a****f");
        let oversized = "x".repeat(MAX_MASKING_BYTES + 1);
        assert!(policy.apply("message", &oversized).redacted);
        assert_eq!(policy.apply("other", &oversized).text, oversized);
        assert!(
            !MaskingPolicy::default()
                .apply("message", &oversized)
                .redacted
        );
    }
}
