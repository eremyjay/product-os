//! Bounded producer-reviewed operational explanations.

/// Maximum UTF-8 byte length of an operational explanation.
pub const MAX_EXPLANATION_BYTES: usize = 1024;

/// A borrowed operational explanation explicitly reviewed by its producer.
///
/// Construction checks shape and size, not confidentiality. Producers must
/// remove credentials, user content, external response bodies, and identifying
/// paths before calling [`Self::from_reviewed`]. Consumers must still opt in to
/// exporting the field. Raw exception messages and stacks belong in the
/// separate diagnostics pipeline.
///
/// This type performs no allocation and deliberately does not implement
/// `Display`. Its `Debug` implementation reports only shape metadata.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Explanation<'a> {
    text: &'a str,
    truncated: bool,
}

/// Invalid explanation shape, without echoing the supplied text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExplanationError {
    /// The explanation contains no visible text.
    Empty,
    /// A control character or Unicode direction override was supplied.
    ControlCharacter,
}

impl<'a> Explanation<'a> {
    /// Accepts text whose content has been reviewed by the producer for logging.
    ///
    /// Trims surrounding whitespace and truncates at a UTF-8 boundary. Control
    /// characters and directional formatting controls are rejected, including
    /// those beyond the retained prefix. This does not redact sensitive values.
    pub fn from_reviewed(text: &'a str) -> Result<Self, ExplanationError> {
        if text.chars().any(|c| {
            c.is_control()
                || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        }) {
            return Err(ExplanationError::ControlCharacter);
        }
        let text = text.trim();
        if text.is_empty() {
            return Err(ExplanationError::Empty);
        }
        let truncated = text.len() > MAX_EXPLANATION_BYTES;
        let mut end = text.len().min(MAX_EXPLANATION_BYTES);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        Ok(Self {
            text: &text[..end],
            truncated,
        })
    }

    /// Returns the reviewed text for an explicitly authorized consumer.
    pub const fn as_str(self) -> &'a str {
        self.text
    }

    /// Whether the supplied explanation exceeded the byte limit.
    pub const fn is_truncated(self) -> bool {
        self.truncated
    }
}

impl core::fmt::Debug for Explanation<'_> {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("Explanation")
            .field("bytes", &self.text.len())
            .field("truncated", &self.truncated)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_reviewed_text_and_rejects_empty_or_control_input() {
        let explanation =
            Explanation::from_reviewed(" connection refused after 3 attempts ").unwrap();
        assert_eq!(explanation.as_str(), "connection refused after 3 attempts");
        assert!(!explanation.is_truncated());
        assert_eq!(
            Explanation::from_reviewed("  "),
            Err(ExplanationError::Empty)
        );
        for text in ["failed\nforged record", "failed\0", "failed\u{202e}"] {
            assert_eq!(
                Explanation::from_reviewed(text),
                Err(ExplanationError::ControlCharacter)
            );
        }
    }

    #[test]
    fn truncation_preserves_utf8_and_is_visible_without_allocation() {
        let bytes = [b'a'; MAX_EXPLANATION_BYTES + 1];
        let text = core::str::from_utf8(&bytes).unwrap();
        let explanation = Explanation::from_reviewed(text).unwrap();
        assert_eq!(explanation.as_str().len(), MAX_EXPLANATION_BYTES);
        assert!(explanation.is_truncated());
        let pattern = [0xc3, 0xa9, 0xe2, 0x82, 0xac];
        let mut bytes = [0; 1500];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = pattern[index % pattern.len()];
        }
        let text = core::str::from_utf8(&bytes).unwrap();
        let explanation = Explanation::from_reviewed(text).unwrap();
        assert!(explanation.is_truncated());
        assert!(explanation.as_str().len() <= MAX_EXPLANATION_BYTES);
        assert!(text.is_char_boundary(explanation.as_str().len()));
    }
}
