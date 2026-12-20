//! Iframe / scoped search string parsing (`target%%selector`).

/// Split a scoped search string into `(target, search)`.
///
/// When `search` contains `%%`, the part before is the iframe target id and the part after is
/// the inner selector/query.
/// Same as [`resolve_scoped_search`] but returns `None` target when unscoped.
pub fn parse_scoped_query(query: String) -> (Option<String>, String) {
    let (target, inner) = resolve_scoped_search(query);
    (
        if target.is_empty() {
            None
        } else {
            Some(target)
        },
        inner,
    )
}

pub fn resolve_scoped_search(search: String) -> (String, String) {
    let parts: Vec<&str> = search.split("%%").collect();
    if parts.len() > 1 {
        (
            parts.first().unwrap_or(&"").to_string(),
            parts.get(1).unwrap_or(&"").to_string(),
        )
    } else {
        (String::new(), search)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unscoped_search_returns_empty_target() {
        let (target, inner) = resolve_scoped_search("#btn".into());
        assert_eq!(target, "");
        assert_eq!(inner, "#btn");
    }

    #[test]
    fn scoped_search_splits_on_double_percent() {
        let (target, inner) = resolve_scoped_search("iframe-1%%#submit".into());
        assert_eq!(target, "iframe-1");
        assert_eq!(inner, "#submit");
    }
}
