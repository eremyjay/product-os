//! Utility functions and filters for content processing

/// Filters out hidden files and directories.
///
/// Returns `false` for entries whose filename starts with '.', effectively
/// filtering out:
/// - `.DS_Store` (macOS metadata)
/// - `.git` (version control)
/// - `.hidden` files
/// - Other dot-prefixed files/directories
///
/// # Arguments
///
/// * `entry` - Directory entry to check
///
/// # Returns
///
/// `true` if the entry is not hidden, `false` if it is hidden
#[must_use] 
pub fn is_not_hidden(entry: &walkdir::DirEntry) -> bool {
    entry
        .file_name()
        .to_str()
        .map_or(false, |s| !s.starts_with('.'))
}

/// Filters to only include directories.
///
/// Returns `true` only for entries that are directories, filtering out regular files.
/// Uses metadata to check if entry is a directory.
///
/// # Arguments
///
/// * `entry` - Directory entry to check
///
/// # Returns
///
/// `true` if the entry is a directory, `false` otherwise
///
/// # Panics
///
/// Panics if metadata cannot be accessed (e.g., permission denied, file deleted).
#[must_use] 
pub fn is_directory(entry: &walkdir::DirEntry) -> bool {
    entry.metadata().map(|m| m.is_dir()).unwrap_or(false)
}

/// Normalizes MIME types to standard representations.
///
/// Performs specific normalizations:
/// - `application/javascript` → `text/javascript`
///
/// # Arguments
///
/// * `mime_type` - MIME type string to normalize
///
/// # Returns
///
/// Normalized MIME type string
#[must_use] 
pub fn normalize_mime_type(mime_type: &str) -> String {
    match mime_type {
        "application/javascript" => "text/javascript".to_string(),
        other => other.to_string(),
    }
}

/// Categorizes MIME type into content media type based on prefix.
///
/// Maps MIME type prefixes to `ProductOS` media types:
/// - `image/*` → Image
/// - `video/*` → Video
/// - `audio/*` → Audio
/// - `font/*` → Font
/// - `text/*` → Text
/// - Others → Binary
///
/// # Arguments
///
/// * `mime_type` - MIME type string to categorize
///
/// # Returns
///
/// String identifier for the media category
#[must_use] 
pub fn categorize_mime_type(mime_type: &str) -> &'static str {
    if mime_type.starts_with("image") {
        "image"
    } else if mime_type.starts_with("video") {
        "video"
    } else if mime_type.starts_with("audio") {
        "audio"
    } else if mime_type.starts_with("font") {
        "font"
    } else if mime_type.starts_with("text") {
        "text"
    } else {
        "binary"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_mime_type() {
        assert_eq!(normalize_mime_type("application/javascript"), "text/javascript");
        assert_eq!(normalize_mime_type("text/plain"), "text/plain");
        assert_eq!(normalize_mime_type("image/png"), "image/png");
    }

    #[test]
    fn test_categorize_mime_type() {
        assert_eq!(categorize_mime_type("image/png"), "image");
        assert_eq!(categorize_mime_type("video/mp4"), "video");
        assert_eq!(categorize_mime_type("audio/mpeg"), "audio");
        assert_eq!(categorize_mime_type("font/woff2"), "font");
        assert_eq!(categorize_mime_type("text/plain"), "text");
        assert_eq!(categorize_mime_type("application/pdf"), "binary");
    }
}




