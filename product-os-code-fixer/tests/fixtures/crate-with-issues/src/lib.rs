//! Fixture crate for code-fixer integration tests.
//!
//! Intentional issues (do not remove; tests assert on these):
//! - todo!("not implemented"), unimplemented!(), // FIXME
//! - Clippy: redundant clone, needless_return
//! - Rustfmt: deliberately bad formatting (no space after comma)

/// Placeholder that triggers stub detector.
pub fn with_todo() -> String {
    todo!("not implemented");
}

/// Placeholder that triggers stub detector.
pub fn with_unimplemented() -> u32 {
    unimplemented!();
}

// FIXME: remove before release
pub fn with_fixme_comment() -> bool {
    true
}

/// Deliberately triggers clippy::redundant_clone (and bad formatting for rustfmt).
pub fn with_clippy_and_fmt_issues() -> Vec<u8> {
    let x = vec![1u8,2,3];
    return x.clone();
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_works() {
        assert!(true);
    }
}
