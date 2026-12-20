//! Lightweight token estimation without loading a tokenizer.
//!
//! Provides a character-based heuristic for approximating token counts.
//! This is the fallback used by [`super::model_response::ModelResponse::get_token_usage_or_estimate`]
//! when the backend does not report real token usage statistics.
//!
//! The estimate intentionally overestimates slightly (conservative) so that
//! context budget decisions err on the side of caution.

/// Approximate token count using a character-based heuristic.
///
/// Uses ~3.5 characters per token which is a reasonable middle ground
/// between English prose (~4 chars/token) and code (~3 chars/token).
/// The result is rounded up to be conservative.
pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    (text.len() as f64 / 3.5).ceil() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_empty_string() {
        assert_eq!(estimate_tokens(""), 0);
    }

    #[test]
    fn test_short_string() {
        assert_eq!(estimate_tokens("hi"), 1);
    }

    #[test]
    fn test_typical_sentence() {
        let text = "The quick brown fox jumps over the lazy dog.";
        let estimate = estimate_tokens(text);
        assert!(estimate > 0);
        assert!(estimate >= text.len() / 4);
    }

    #[test]
    fn test_rounds_up() {
        // 7 chars / 3.5 = 2.0 exactly
        assert_eq!(estimate_tokens("1234567"), 2);
        // 8 chars / 3.5 = 2.28... -> ceil = 3
        assert_eq!(estimate_tokens("12345678"), 3);
    }

    #[test]
    fn test_large_text() {
        let text = "a".repeat(10_000);
        let estimate = estimate_tokens(&text);
        // 10000 / 3.5 = 2857.14 -> ceil = 2858
        assert_eq!(estimate, 2858);
    }
}
