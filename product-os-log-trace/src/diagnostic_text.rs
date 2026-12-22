//! Bounded text received from an external tracing source.

/// Maximum exported diagnostic text length in UTF-8 bytes.
pub const MAX_DIAGNOSTIC_TEXT_BYTES: usize = 4096;

/// Unreviewed diagnostic text. Content may contain sensitive information.
/// Exporters should apply the host's configured masking policy before output.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct DiagnosticText<'a> {
    text: &'a str,
    truncated: bool,
}

impl core::fmt::Debug for DiagnosticText<'_> {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("DiagnosticText")
            .field("bytes", &self.text.len())
            .field("truncated", &self.truncated)
            .finish()
    }
}

impl<'a> DiagnosticText<'a> {
    /// Bound text at a UTF-8 boundary without changing its content.
    pub fn new(text: &'a str) -> Self {
        let mut end = text.len().min(MAX_DIAGNOSTIC_TEXT_BYTES);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        Self {
            text: &text[..end],
            truncated: end < text.len(),
        }
    }

    /// Return the retained text.
    pub const fn as_str(self) -> &'a str {
        self.text
    }

    /// Whether the source text exceeded the bound.
    pub const fn is_truncated(self) -> bool {
        self.truncated
    }
}
