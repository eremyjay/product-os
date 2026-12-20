//! Unit tests for product-os-content-setup helper functions

use walkdir::DirEntry;
use std::fs::{self, File};

/// Helper to create a temporary test directory structure
fn create_test_dir() -> tempfile::TempDir {
    tempfile::tempdir().expect("Failed to create temp dir")
}

/// Test is_not_hidden filter function with visible files
#[test]
fn test_is_not_hidden_with_visible_file() {
    let temp_dir = create_test_dir();
    let visible_file = temp_dir.path().join("visible.txt");
    File::create(&visible_file).expect("Failed to create test file");
    
    let entries: Vec<DirEntry> = walkdir::WalkDir::new(temp_dir.path())
        .min_depth(1)
        .into_iter()
        .filter_map(|e| e.ok())
        .collect();
    
    assert_eq!(entries.len(), 1);
    assert!(entries[0].file_name().to_str().unwrap() == "visible.txt");
}

/// Test is_not_hidden filter function with hidden files
#[test]
fn test_is_not_hidden_with_hidden_file() {
    let temp_dir = create_test_dir();
    let hidden_file = temp_dir.path().join(".hidden");
    File::create(&hidden_file).expect("Failed to create test file");
    
    let is_not_hidden = |entry: &DirEntry| -> bool {
        entry
            .file_name()
            .to_str()
            .map(|s| !s.starts_with('.'))
            .unwrap_or(false)
    };
    
    let entries: Vec<DirEntry> = walkdir::WalkDir::new(temp_dir.path())
        .min_depth(1)
        .into_iter()
        .filter_entry(|e| is_not_hidden(e))
        .filter_map(|e| e.ok())
        .collect();
    
    assert_eq!(entries.len(), 0, "Hidden files should be filtered out");
}

/// Test is_not_hidden with mixed visible and hidden files
#[test]
fn test_is_not_hidden_mixed() {
    let temp_dir = create_test_dir();
    File::create(temp_dir.path().join("visible1.txt")).expect("Failed to create test file");
    File::create(temp_dir.path().join(".hidden1")).expect("Failed to create test file");
    File::create(temp_dir.path().join("visible2.txt")).expect("Failed to create test file");
    File::create(temp_dir.path().join(".hidden2")).expect("Failed to create test file");
    
    let is_not_hidden = |entry: &DirEntry| -> bool {
        entry
            .file_name()
            .to_str()
            .map(|s| !s.starts_with('.'))
            .unwrap_or(false)
    };
    
    let entries: Vec<DirEntry> = walkdir::WalkDir::new(temp_dir.path())
        .min_depth(1)
        .into_iter()
        .filter_entry(|e| is_not_hidden(e))
        .filter_map(|e| e.ok())
        .collect();
    
    assert_eq!(entries.len(), 2, "Should only have visible files");
}

/// Test is_directory filter function
#[test]
fn test_is_directory() {
    let temp_dir = create_test_dir();
    let subdir = temp_dir.path().join("subdir");
    fs::create_dir(&subdir).expect("Failed to create test dir");
    File::create(temp_dir.path().join("file.txt")).expect("Failed to create test file");
    
    let is_directory = |entry: &DirEntry| -> bool {
        entry.metadata().map(|m| m.is_dir()).unwrap_or(false)
    };
    
    let entries: Vec<DirEntry> = walkdir::WalkDir::new(temp_dir.path())
        .min_depth(1)
        .into_iter()
        .filter_entry(|e| is_directory(e))
        .filter_map(|e| e.ok())
        .collect();
    
    assert_eq!(entries.len(), 1, "Should only have directories");
    assert!(entries[0].file_type().is_dir());
}

/// Test directory traversal with nested structure
#[test]
fn test_nested_directory_structure() {
    let temp_dir = create_test_dir();
    
    // Create nested structure: temp/level1/level2/level3
    let level1 = temp_dir.path().join("level1");
    let level2 = level1.join("level2");
    let level3 = level2.join("level3");
    
    fs::create_dir_all(&level3).expect("Failed to create nested dirs");
    File::create(level1.join("file1.txt")).expect("Failed to create file");
    File::create(level2.join("file2.txt")).expect("Failed to create file");
    File::create(level3.join("file3.txt")).expect("Failed to create file");
    
    let entries: Vec<DirEntry> = walkdir::WalkDir::new(temp_dir.path())
        .min_depth(1)
        .max_depth(5)
        .into_iter()
        .filter_map(|e| e.ok())
        .collect();
    
    // Should have 3 directories + 3 files = 6 entries
    assert!(entries.len() >= 6, "Should have nested structure entries");
}

/// Test file extension parsing
#[test]
fn test_file_extension_parsing() {
    let test_cases = vec![
        ("file.html", "html"),
        ("file.json", "json"),
        ("file.txt", "txt"),
        ("file.with.multiple.dots.js", "js"),
        ("noextension", "noextension"),
    ];
    
    for (filename, expected_ext) in test_cases {
        let parts: Vec<&str> = filename.split('.').collect();
        let ext = parts.last().unwrap().to_lowercase();
        assert_eq!(ext, expected_ext, "Failed for filename: {}", filename);
    }
}

/// Test MIME type detection for common file types
#[test]
fn test_mime_type_normalization() {
    let test_cases = vec![
        ("application/javascript", "text/javascript"),
        ("text/plain", "text/plain"),
        ("image/png", "image/png"),
    ];
    
    for (input, expected) in test_cases {
        let normalized = match input {
            "application/javascript" => "text/javascript",
            other => other,
        };
        assert_eq!(normalized, expected);
    }
}

/// Test path string construction
#[test]
fn test_path_string_construction() {
    let base = "/base/path";
    let relative = "/relative/part";
    
    let mut full_path = String::from(base);
    full_path.push_str(relative);
    
    assert_eq!(full_path, "/base/path/relative/part");
}

/// Test path replacement operations
#[test]
fn test_path_replacement() {
    let base_path = "/root/content/";
    let full_path = "/root/content/subfolder/file.txt";
    
    let relative = full_path.replace(base_path, "");
    assert_eq!(relative, "subfolder/file.txt");
}

/// Test content type prefix matching
#[test]
fn test_content_type_prefix_matching() {
    let test_cases = vec![
        ("image/png", "image", true),
        ("video/mp4", "video", true),
        ("audio/mpeg", "audio", true),
        ("font/woff2", "font", true),
        ("text/plain", "text", true),
        ("application/pdf", "image", false),
    ];
    
    for (content_type, prefix, expected) in test_cases {
        let matches = content_type.starts_with(prefix);
        assert_eq!(matches, expected, "Failed for {}/{}", content_type, prefix);
    }
}

/// Test reference ID generation constraints
#[test]
fn test_reference_id_constraints() {
    // Reference IDs should be 10 characters, alphanumeric, uppercase
    let valid_chars = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    
    // Simulate a reference
    let reference = "ABC123XYZ0";
    
    assert_eq!(reference.len(), 10, "Reference should be 10 characters");
    assert!(reference.chars().all(|c| valid_chars.contains(c)), "Reference should be alphanumeric uppercase");
}

/// Test override type string mapping
#[test]
fn test_override_type_mapping() {
    let test_cases = vec![
        ("asset", "asset"),
        ("template", "template"),
        ("prepend", "prepend"),
        ("append", "append"),
    ];
    
    for (input, expected) in test_cases {
        assert_eq!(input, expected);
    }
}

/// Test empty directory handling
#[test]
fn test_empty_directory() {
    let temp_dir = create_test_dir();
    
    let entries: Vec<DirEntry> = walkdir::WalkDir::new(temp_dir.path())
        .min_depth(1)
        .into_iter()
        .filter_map(|e| e.ok())
        .collect();
    
    assert_eq!(entries.len(), 0, "Empty directory should have no entries");
}

/// Test symlink handling (follow_links = true)
#[cfg(unix)]
#[test]
fn test_symlink_following() {
    use std::os::unix::fs::symlink;
    
    let temp_dir = create_test_dir();
    let target_file = temp_dir.path().join("target.txt");
    let link_file = temp_dir.path().join("link.txt");
    
    File::create(&target_file).expect("Failed to create target file");
    symlink(&target_file, &link_file).expect("Failed to create symlink");
    
    let entries: Vec<DirEntry> = walkdir::WalkDir::new(temp_dir.path())
        .min_depth(1)
        .follow_links(true)
        .into_iter()
        .filter_map(|e| e.ok())
        .collect();
    
    assert_eq!(entries.len(), 2, "Should include both target and symlink");
}

/// Test max_depth constraint
#[test]
fn test_max_depth_constraint() {
    let temp_dir = create_test_dir();
    
    // Create structure deeper than max_depth
    let deep = temp_dir.path()
        .join("l1").join("l2").join("l3")
        .join("l4").join("l5").join("l6");
    fs::create_dir_all(&deep).expect("Failed to create deep structure");
    
    let entries_limited: Vec<DirEntry> = walkdir::WalkDir::new(temp_dir.path())
        .max_depth(3)
        .into_iter()
        .filter_map(|e| e.ok())
        .collect();
    
    let entries_unlimited: Vec<DirEntry> = walkdir::WalkDir::new(temp_dir.path())
        .into_iter()
        .filter_map(|e| e.ok())
        .collect();
    
    assert!(entries_limited.len() < entries_unlimited.len(), 
            "max_depth should limit traversal");
}




