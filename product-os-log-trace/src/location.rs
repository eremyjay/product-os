//! Reviewed source-code pointers, never runtime filesystem paths.

/// A bounded code pointer whose path is relative to its producer crate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CodeLocation {
    component: &'static str,
    path: &'static str,
    line: u32,
    column: u32,
}

/// Invalid source-code metadata; contains no rejected input.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CodeLocationError {
    /// Component is empty, oversized, or contains unsupported characters.
    InvalidComponent,
    /// Path is not a bounded Rust source path under an approved crate root.
    InvalidPath,
    /// Source positions must be one-based.
    InvalidPosition,
}

impl CodeLocation {
    /// Capture the caller's compiler location relative to the producer's manifest.
    ///
    /// Pass `env!("CARGO_MANIFEST_DIR")` from the producer crate. A wrapper
    /// should also use `#[track_caller]` to preserve its caller's location.
    #[track_caller]
    pub fn caller(
        component: &'static str,
        manifest_dir: &'static str,
    ) -> Result<Self, CodeLocationError> {
        let location = core::panic::Location::caller();
        Self::from_compiler_location(
            component,
            manifest_dir,
            location.file(),
            location.line(),
            location.column(),
        )
    }

    /// Validate producer-owned metadata without allocating.
    ///
    /// Paths must use `/`, end in `.rs`, and begin with `src/`, `tests/`,
    /// `examples/`, or `benches/`, or equal `build.rs`. Absolute paths, parent
    /// traversal, empty segments, URL syntax, and control characters are rejected.
    pub fn new(
        component: &'static str,
        path: &'static str,
        line: u32,
        column: u32,
    ) -> Result<Self, CodeLocationError> {
        if component.is_empty()
            || component.len() > 96
            || !component
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(CodeLocationError::InvalidComponent);
        }
        if path.len() > 256
            || !path.ends_with(".rs")
            || !(path == "build.rs"
                || ["src/", "tests/", "examples/", "benches/"]
                    .iter()
                    .any(|root| path.starts_with(root)))
            || !path
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/'))
            || path
                .split('/')
                .any(|segment| segment.is_empty() || segment == "." || segment == "..")
        {
            return Err(CodeLocationError::InvalidPath);
        }
        if line == 0 || column == 0 {
            return Err(CodeLocationError::InvalidPosition);
        }
        Ok(Self {
            component,
            path,
            line,
            column,
        })
    }

    /// Normalize compiler metadata relative to a known crate manifest directory.
    ///
    /// Pass `env!("CARGO_MANIFEST_DIR")` from the producer crate. Unknown absolute
    /// layouts (including unmatched path remapping) fail closed. No heuristic
    /// search for a directory named `src` is used, so nested source directories
    /// keep their correct relative location. Never pass request or error paths.
    pub fn from_compiler_location(
        component: &'static str,
        manifest_dir: &'static str,
        path: &'static str,
        line: u32,
        column: u32,
    ) -> Result<Self, CodeLocationError> {
        let relative = path
            .strip_prefix(manifest_dir)
            .and_then(|suffix| suffix.strip_prefix('/'))
            .unwrap_or(path);
        Self::new(component, relative, line, column)
    }

    /// Producer component or crate name.
    pub const fn component(self) -> &'static str {
        self.component
    }
    /// Validated crate-relative source path.
    pub const fn path(self) -> &'static str {
        self.path
    }
    /// One-based source line.
    pub const fn line(self) -> u32 {
        self.line
    }
    /// One-based source column.
    pub const fn column(self) -> u32 {
        self.column
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_code_paths_and_discards_machine_prefixes() {
        let location = CodeLocation::from_compiler_location(
            "product-os-test",
            "/home/PRIVATE/build/src/crate",
            "/home/PRIVATE/build/src/crate/src/worker.rs",
            12,
            3,
        )
        .unwrap();
        assert_eq!(location.path(), "src/worker.rs");
        assert_eq!(location.line(), 12);
        assert_eq!(location.column(), 3);
        let nested = CodeLocation::from_compiler_location(
            "test",
            "/crate",
            "/crate/src/tasks/tests/check.rs",
            1,
            1,
        )
        .unwrap();
        assert_eq!(nested.path(), "src/tasks/tests/check.rs");
        assert!(CodeLocation::from_compiler_location(
            "test",
            "/crate",
            "/another/src/private.rs",
            1,
            1
        )
        .is_err());
        for path in [
            "/home/PRIVATE/file.rs",
            "src/../secret.rs",
            "src//worker.rs",
            "src/./worker.rs",
            "src/token?secret.rs",
            "src/file\n.rs",
            "C:\\private\\file.rs",
        ] {
            assert_eq!(
                CodeLocation::new("test", path, 1, 1),
                Err(CodeLocationError::InvalidPath)
            );
        }
        assert_eq!(
            CodeLocation::new("test", "src/lib.rs", 0, 1),
            Err(CodeLocationError::InvalidPosition)
        );
        assert_eq!(
            CodeLocation::new("secret/component", "src/lib.rs", 1, 1),
            Err(CodeLocationError::InvalidComponent)
        );
    }
}
