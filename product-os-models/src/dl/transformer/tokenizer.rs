//! Basic text tokenisation for Transformer text classifiers.
//!
//! Provides two tokeniser variants:
//!
//! - [`SimpleTokenizer`]: whitespace + punctuation splitter with a learned vocabulary
//! - [`CharTokenizer`]: character-level tokeniser (every character is a token)
//!
//! Both support vocabulary building from a corpus, encoding text into token
//! ID sequences with padding/truncation, and special tokens (PAD, UNK).

use std::collections::HashMap;

// ---------------------------------------------------------------------------
// Special token IDs
// ---------------------------------------------------------------------------

/// Padding token ID (always 0).
pub const PAD_TOKEN_ID: usize = 0;

/// Unknown token ID (always 1).
pub const UNK_TOKEN_ID: usize = 1;

/// First available ID for vocabulary tokens.
const VOCAB_START_ID: usize = 2;

// ---------------------------------------------------------------------------
// Tokenizer enum
// ---------------------------------------------------------------------------

/// Tokeniser for text preprocessing.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum Tokenizer {
    /// Whitespace + punctuation tokeniser with vocabulary.
    Simple(SimpleTokenizer),
    /// Character-level tokeniser.
    CharLevel(CharTokenizer),
}

impl Tokenizer {
    /// Build vocabulary from a corpus of texts.
    pub fn fit(&mut self, texts: &[String]) {
        match self {
            Tokenizer::Simple(t) => t.fit(texts),
            Tokenizer::CharLevel(t) => t.fit(texts),
        }
    }

    /// Encode a text string into a padded/truncated sequence of token IDs.
    pub fn encode(&self, text: &str, max_len: usize) -> Vec<usize> {
        match self {
            Tokenizer::Simple(t) => t.encode(text, max_len),
            Tokenizer::CharLevel(t) => t.encode(text, max_len),
        }
    }

    /// Get the vocabulary size (including special tokens).
    pub fn vocab_size(&self) -> usize {
        match self {
            Tokenizer::Simple(t) => t.vocab_size(),
            Tokenizer::CharLevel(t) => t.vocab_size(),
        }
    }

    /// Get the padding token ID.
    pub fn pad_token_id(&self) -> usize {
        PAD_TOKEN_ID
    }

    /// Create a simple tokeniser with the given max vocabulary size.
    pub fn simple(max_vocab_size: usize) -> Self {
        Tokenizer::Simple(SimpleTokenizer::new(max_vocab_size))
    }

    /// Create a character-level tokeniser.
    pub fn char_level() -> Self {
        Tokenizer::CharLevel(CharTokenizer::new())
    }
}

// ---------------------------------------------------------------------------
// Simple Tokenizer
// ---------------------------------------------------------------------------

/// Whitespace and punctuation tokeniser.
///
/// Splits text on whitespace and common punctuation, lowercases all tokens,
/// and builds a vocabulary from the training corpus. Tokens not in the
/// vocabulary are mapped to `UNK_TOKEN_ID`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SimpleTokenizer {
    /// Token -> ID mapping.
    vocab: HashMap<String, usize>,
    /// Maximum vocabulary size (excluding special tokens).
    max_vocab_size: usize,
}

impl SimpleTokenizer {
    /// Create a new simple tokeniser.
    pub fn new(max_vocab_size: usize) -> Self {
        Self {
            vocab: HashMap::new(),
            max_vocab_size,
        }
    }

    /// Build the vocabulary from a corpus.
    ///
    /// Counts token frequencies and keeps the top `max_vocab_size` tokens.
    pub fn fit(&mut self, texts: &[String]) {
        let mut freq: HashMap<String, usize> = HashMap::new();
        for text in texts {
            for token in Self::tokenise(text) {
                *freq.entry(token).or_insert(0) += 1;
            }
        }

        // Sort by frequency descending, then alphabetically for stability
        let mut sorted: Vec<(String, usize)> = freq.into_iter().collect();
        sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        self.vocab.clear();
        for (i, (token, _count)) in sorted.into_iter().take(self.max_vocab_size).enumerate() {
            self.vocab.insert(token, VOCAB_START_ID + i);
        }
    }

    /// Encode text into a sequence of token IDs with padding/truncation.
    pub fn encode(&self, text: &str, max_len: usize) -> Vec<usize> {
        let tokens = Self::tokenise(text);
        let mut ids: Vec<usize> = tokens
            .into_iter()
            .map(|t| *self.vocab.get(&t).unwrap_or(&UNK_TOKEN_ID))
            .collect();

        // Truncate
        ids.truncate(max_len);

        // Pad
        while ids.len() < max_len {
            ids.push(PAD_TOKEN_ID);
        }

        ids
    }

    /// Get vocabulary size including special tokens.
    pub fn vocab_size(&self) -> usize {
        self.vocab.len() + VOCAB_START_ID
    }

    /// Split text into tokens (lowercase, split on whitespace + punctuation).
    fn tokenise(text: &str) -> Vec<String> {
        let text = text.to_lowercase();
        let mut tokens = Vec::new();
        let mut current = String::new();

        for ch in text.chars() {
            if ch.is_alphanumeric() {
                current.push(ch);
            } else {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
                if ch.is_ascii_punctuation() {
                    tokens.push(ch.to_string());
                }
                // Whitespace: just split, don't add as token
            }
        }
        if !current.is_empty() {
            tokens.push(current);
        }
        tokens
    }
}

// ---------------------------------------------------------------------------
// Character Tokenizer
// ---------------------------------------------------------------------------

/// Character-level tokeniser.
///
/// Each character is its own token. Builds a vocabulary from the training
/// corpus. Unknown characters are mapped to `UNK_TOKEN_ID`.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CharTokenizer {
    /// Character -> ID mapping.
    vocab: HashMap<char, usize>,
}

impl CharTokenizer {
    /// Create a new character-level tokeniser.
    pub fn new() -> Self {
        Self {
            vocab: HashMap::new(),
        }
    }

    /// Build the vocabulary from a corpus.
    pub fn fit(&mut self, texts: &[String]) {
        let mut chars: Vec<char> = texts
            .iter()
            .flat_map(|t| t.chars())
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();
        chars.sort();

        self.vocab.clear();
        for (i, ch) in chars.into_iter().enumerate() {
            self.vocab.insert(ch, VOCAB_START_ID + i);
        }
    }

    /// Encode text into character-level token IDs.
    pub fn encode(&self, text: &str, max_len: usize) -> Vec<usize> {
        let mut ids: Vec<usize> = text
            .chars()
            .map(|ch| *self.vocab.get(&ch).unwrap_or(&UNK_TOKEN_ID))
            .collect();

        ids.truncate(max_len);
        while ids.len() < max_len {
            ids.push(PAD_TOKEN_ID);
        }
        ids
    }

    /// Get vocabulary size including special tokens.
    pub fn vocab_size(&self) -> usize {
        self.vocab.len() + VOCAB_START_ID
    }
}

impl Default for CharTokenizer {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_simple_tokenizer_fit() {
        let mut tok = SimpleTokenizer::new(100);
        let texts = vec![
            "Hello world".to_string(),
            "Hello rust".to_string(),
            "World of rust".to_string(),
        ];
        tok.fit(&texts);

        assert!(tok.vocab_size() > VOCAB_START_ID);
        assert!(tok.vocab.contains_key("hello"));
        assert!(tok.vocab.contains_key("world"));
        assert!(tok.vocab.contains_key("rust"));
    }

    #[test]
    fn test_simple_tokenizer_encode() {
        let mut tok = SimpleTokenizer::new(100);
        let texts = vec!["hello world".to_string()];
        tok.fit(&texts);

        let ids = tok.encode("hello world", 5);
        assert_eq!(ids.len(), 5);
        assert_ne!(ids[0], PAD_TOKEN_ID); // "hello"
        assert_ne!(ids[1], PAD_TOKEN_ID); // "world"
        assert_eq!(ids[2], PAD_TOKEN_ID); // padding
        assert_eq!(ids[3], PAD_TOKEN_ID);
        assert_eq!(ids[4], PAD_TOKEN_ID);
    }

    #[test]
    fn test_simple_tokenizer_truncation() {
        let mut tok = SimpleTokenizer::new(100);
        let texts = vec!["a b c d e f".to_string()];
        tok.fit(&texts);

        let ids = tok.encode("a b c d e f", 3);
        assert_eq!(ids.len(), 3);
    }

    #[test]
    fn test_simple_tokenizer_unk() {
        let mut tok = SimpleTokenizer::new(100);
        let texts = vec!["hello world".to_string()];
        tok.fit(&texts);

        let ids = tok.encode("hello unknown_word world", 5);
        assert_eq!(ids.len(), 5);
        // "unknown_word" is not in vocab -> UNK
        assert_eq!(ids[1], UNK_TOKEN_ID);
    }

    #[test]
    fn test_simple_tokenizer_punctuation() {
        let mut tok = SimpleTokenizer::new(100);
        let texts = vec!["hello, world!".to_string()];
        tok.fit(&texts);

        let ids = tok.encode("hello, world!", 10);
        // Should produce: "hello", ",", "world", "!" + padding
        assert_ne!(ids[0], PAD_TOKEN_ID); // hello
        assert_ne!(ids[1], PAD_TOKEN_ID); // ,
        assert_ne!(ids[2], PAD_TOKEN_ID); // world
        assert_ne!(ids[3], PAD_TOKEN_ID); // !
        assert_eq!(ids[4], PAD_TOKEN_ID); // padding
    }

    #[test]
    fn test_simple_tokenizer_max_vocab() {
        let mut tok = SimpleTokenizer::new(2);
        let texts = vec!["a b c d e".to_string()];
        tok.fit(&texts);

        // Only top 2 tokens should be in vocab (+ special tokens)
        assert_eq!(tok.vocab.len(), 2);
    }

    #[test]
    fn test_char_tokenizer_fit() {
        let mut tok = CharTokenizer::new();
        let texts = vec!["hello".to_string()];
        tok.fit(&texts);

        // 'h', 'e', 'l', 'o' = 4 unique chars
        assert_eq!(tok.vocab.len(), 4);
        assert_eq!(tok.vocab_size(), 4 + VOCAB_START_ID);
    }

    #[test]
    fn test_char_tokenizer_encode() {
        let mut tok = CharTokenizer::new();
        let texts = vec!["abc".to_string()];
        tok.fit(&texts);

        let ids = tok.encode("abc", 5);
        assert_eq!(ids.len(), 5);
        assert_ne!(ids[0], PAD_TOKEN_ID); // 'a'
        assert_ne!(ids[1], PAD_TOKEN_ID); // 'b'
        assert_ne!(ids[2], PAD_TOKEN_ID); // 'c'
        assert_eq!(ids[3], PAD_TOKEN_ID); // padding
        assert_eq!(ids[4], PAD_TOKEN_ID);
    }

    #[test]
    fn test_char_tokenizer_unk() {
        let mut tok = CharTokenizer::new();
        let texts = vec!["ab".to_string()];
        tok.fit(&texts);

        let ids = tok.encode("axb", 5);
        // 'x' not in vocab -> UNK
        assert_eq!(ids[1], UNK_TOKEN_ID);
    }

    #[test]
    fn test_tokenizer_enum_simple() {
        let mut tok = Tokenizer::simple(100);
        tok.fit(&["hello world".to_string()]);
        let ids = tok.encode("hello world", 5);
        assert_eq!(ids.len(), 5);
        assert!(tok.vocab_size() > VOCAB_START_ID);
    }

    #[test]
    fn test_tokenizer_enum_char_level() {
        let mut tok = Tokenizer::char_level();
        tok.fit(&["abc".to_string()]);
        let ids = tok.encode("abc", 5);
        assert_eq!(ids.len(), 5);
    }

    #[test]
    fn test_tokenizer_pad_token_id() {
        let tok = Tokenizer::simple(100);
        assert_eq!(tok.pad_token_id(), PAD_TOKEN_ID);
    }

    #[test]
    fn test_tokenizer_serialization() {
        let mut tok = Tokenizer::simple(100);
        tok.fit(&["hello world rust".to_string()]);
        let json = serde_json::to_string(&tok).unwrap();
        let de: Tokenizer = serde_json::from_str(&json).unwrap();
        assert_eq!(tok.vocab_size(), de.vocab_size());
    }
}
