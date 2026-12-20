//! Security utilities for content setup operations

use std::path::Path;

/// Maximum file size for content files (100 MB)
pub const MAX_FILE_SIZE: u64 = 100 * 1024 * 1024;

/// Maximum depth for directory traversal
pub const MAX_TRAVERSAL_DEPTH: usize = 10;

/// Validates that a path doesn't attempt directory traversal attacks.
///
/// Checks for:
/// - `..` components that could escape the base directory
/// - Absolute paths when relative expected
/// - Symlink loops (when following links)
///
/// # Arguments
///
/// * `path` - Path to validate
/// * `base` - Base directory that path should be contained within
///
/// # Returns
///
/// `Ok(())` if path is safe, `Err` with description if potentially malicious
///
/// # Examples
///
/// ```ignore
/// use std::path::Path;
/// use product_os_content_setup::security::validate_path;
///
/// let base = Path::new("/content");
/// let safe_path = Path::new("/content/subdir/file.txt");
/// let unsafe_path = Path::new("/content/../../../etc/passwd");
///
/// assert!(validate_path(safe_path, base).is_ok());
/// assert!(validate_path(unsafe_path, base).is_err());
/// ```
pub fn validate_path(path: &Path, base: &Path) -> Result<(), String> {
    // Canonicalize to resolve .. and symlinks
    let canonical_path = path
        .canonicalize()
        .map_err(|e| format!("Failed to canonicalize path: {e}"))?;

    let canonical_base = base
        .canonicalize()
        .map_err(|e| format!("Failed to canonicalize base: {e}"))?;

    // Ensure the path starts with the base
    if !canonical_path.starts_with(&canonical_base) {
        return Err(format!(
            "Path traversal detected: {} is outside of {}",
            canonical_path.display(),
            canonical_base.display()
        ));
    }

    Ok(())
}

/// Checks if a file size is within acceptable limits.
///
/// # Arguments
///
/// * `size` - File size in bytes
///
/// # Returns
///
/// `true` if size is acceptable, `false` if too large
#[must_use] 
pub fn is_file_size_acceptable(size: u64) -> bool {
    size <= MAX_FILE_SIZE
}

/// Sanitizes a filename by removing or replacing dangerous characters.
///
/// Removes:
/// - Null bytes
/// - Path separators (/ and \)
/// - Control characters
///
/// # Arguments
///
/// * `filename` - Original filename
///
/// # Returns
///
/// Sanitized filename safe for filesystem operations
#[must_use] 
pub fn sanitize_filename(filename: &str) -> String {
    filename
        .chars()
        .filter(|&c| {
            // Allow alphanumeric, spaces, hyphens, underscores, and dots
            c.is_alphanumeric()
                || c == ' '
                || c == '-'
                || c == '_'
                || c == '.'
        })
        .collect()
}

/// Validates a MIME type string.
///
/// Ensures MIME type follows the pattern: type/subtype
///
/// # Arguments
///
/// * `mime_type` - MIME type string to validate
///
/// # Returns
///
/// `true` if MIME type is valid format, `false` otherwise
#[must_use] 
pub fn is_valid_mime_type(mime_type: &str) -> bool {
    let parts: Vec<&str> = mime_type.split('/').collect();
    if parts.len() != 2 {
        return false;
    }

    // Check that both parts are non-empty and contain only valid characters
    parts.iter().all(|part| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '+' || c == '.')
    })
}

/// Checks if a directory depth is within safe limits.
///
/// # Arguments
///
/// * `depth` - Current traversal depth
///
/// # Returns
///
/// `true` if depth is safe, `false` if too deep
#[must_use] 
pub fn is_depth_safe(depth: usize) -> bool {
    depth <= MAX_TRAVERSAL_DEPTH
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_filename() {
        assert_eq!(sanitize_filename("normal.txt"), "normal.txt");
        assert_eq!(sanitize_filename("file with spaces.txt"), "file with spaces.txt");
        assert_eq!(sanitize_filename("file/with/slashes.txt"), "filewithslashes.txt");
        assert_eq!(sanitize_filename("file\x00with\x00nulls.txt"), "filewithnulls.txt");
        assert_eq!(sanitize_filename("file<script>.txt"), "filescript.txt");
    }

    #[test]
    fn test_is_valid_mime_type() {
        assert!(is_valid_mime_type("text/plain"));
        assert!(is_valid_mime_type("application/json"));
        assert!(is_valid_mime_type("image/svg+xml"));
        assert!(!is_valid_mime_type("notamimetype"));
        assert!(!is_valid_mime_type("/invalid"));
        assert!(!is_valid_mime_type("invalid/"));
        assert!(!is_valid_mime_type("text/plain/extra"));
    }

    #[test]
    fn test_is_file_size_acceptable() {
        assert!(is_file_size_acceptable(1024)); // 1 KB
        assert!(is_file_size_acceptable(1024 * 1024)); // 1 MB
        assert!(is_file_size_acceptable(50 * 1024 * 1024)); // 50 MB
        assert!(is_file_size_acceptable(MAX_FILE_SIZE)); // Exactly at limit
        assert!(!is_file_size_acceptable(MAX_FILE_SIZE + 1)); // Over limit
    }

    #[test]
    fn test_is_depth_safe() {
        assert!(is_depth_safe(0));
        assert!(is_depth_safe(5));
        assert!(is_depth_safe(MAX_TRAVERSAL_DEPTH));
        assert!(!is_depth_safe(MAX_TRAVERSAL_DEPTH + 1));
    }
}




