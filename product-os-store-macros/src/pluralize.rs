//! Simple English pluralization for table name generation.
//!
//! Provides a focused `pluralize` function that handles common English
//! pluralization rules, replacing the `Inflector` dependency.

/// Pluralizes an English word following standard rules.
///
/// Handles irregular plurals, sibilant endings, consonant+y, and the general case.
pub(crate) fn pluralize(word: &str) -> String {
    if word.is_empty() {
        return String::new();
    }

    let lower = word.to_lowercase();

    if let Some(irregular) = irregular_plural(&lower) {
        return match_case(word, &irregular);
    }

    if lower.len() > 1
        && (lower.ends_with('s')
            || lower.ends_with("sh")
            || lower.ends_with("ch")
            || lower.ends_with('x')
            || lower.ends_with('z'))
    {
        return format!("{}es", word);
    }

    if lower.ends_with('y') {
        let before_y = lower.as_bytes().get(lower.len() - 2).copied();
        let is_vowel_before_y = matches!(before_y, Some(b'a' | b'e' | b'i' | b'o' | b'u'));
        if !is_vowel_before_y {
            return format!("{}ies", &word[..word.len() - 1]);
        }
    }

    if lower.ends_with("fe") {
        return format!("{}ves", &word[..word.len() - 2]);
    }
    if lower.ends_with('f') && !lower.ends_with("ff") {
        return format!("{}ves", &word[..word.len() - 1]);
    }

    if word.len() > 1 && word.chars().all(|c| c.is_uppercase() || !c.is_alphabetic()) {
        format!("{}S", word)
    } else {
        format!("{}s", word)
    }
}

fn irregular_plural(lower: &str) -> Option<String> {
    let result = match lower {
        "person" => "people",
        "child" => "children",
        "man" => "men",
        "woman" => "women",
        "mouse" => "mice",
        "goose" => "geese",
        "tooth" => "teeth",
        "foot" => "feet",
        "ox" => "oxen",
        "datum" => "data",
        "medium" => "media",
        "criterion" => "criteria",
        "phenomenon" => "phenomena",
        _ => return None,
    };
    Some(result.to_string())
}

/// Transfers the case pattern from the original word to the replacement.
fn match_case(original: &str, replacement: &str) -> String {
    if original.chars().all(|c| c.is_uppercase()) {
        return replacement.to_uppercase();
    }

    let first_char_upper = original.chars().next().map_or(false, |c| c.is_uppercase());
    if first_char_upper {
        let mut chars = replacement.chars();
        match chars.next() {
            Some(first) => {
                let upper: String = first.to_uppercase().collect();
                format!("{}{}", upper, chars.as_str())
            }
            None => String::new(),
        }
    } else {
        replacement.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_regular_nouns() {
        assert_eq!(pluralize("User"), "Users");
        assert_eq!(pluralize("Product"), "Products");
        assert_eq!(pluralize("UserProfile"), "UserProfiles");
    }

    #[test]
    fn test_sibilant_endings() {
        assert_eq!(pluralize("Status"), "Statuses");
        assert_eq!(pluralize("Branch"), "Branches");
        assert_eq!(pluralize("Box"), "Boxes");
    }

    #[test]
    fn test_consonant_y() {
        assert_eq!(pluralize("Category"), "Categories");
        assert_eq!(pluralize("Company"), "Companies");
        assert_eq!(pluralize("History"), "Histories");
    }

    #[test]
    fn test_vowel_y() {
        assert_eq!(pluralize("Key"), "Keys");
        assert_eq!(pluralize("Day"), "Days");
    }

    #[test]
    fn test_irregular() {
        assert_eq!(pluralize("Person"), "People");
        assert_eq!(pluralize("Child"), "Children");
    }

    #[test]
    fn test_short_names() {
        assert_eq!(pluralize("X"), "Xs");
        assert_eq!(pluralize("API"), "APIS");
    }

    #[test]
    fn test_empty() {
        assert_eq!(pluralize(""), "");
    }
}
