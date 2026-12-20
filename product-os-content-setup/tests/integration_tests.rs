//! Integration tests for product-os-content-setup
//!
//! Note: Full integration tests require a mock or real ProductOSRelationalStore.
//! These tests focus on testing components that can be tested in isolation.

use std::fs::{self, File};
use std::io::Write;
use tempfile::TempDir;

/// Helper to create a test directory with content structure
fn create_test_content_structure() -> TempDir {
    let temp_dir = tempfile::tempdir().expect("Failed to create temp dir");
    let base = temp_dir.path();
    
    // Create standard content structure
    fs::create_dir_all(base.join("assets/js")).expect("Failed to create js dir");
    fs::create_dir_all(base.join("assets/css")).expect("Failed to create css dir");
    fs::create_dir_all(base.join("assets/fonts")).expect("Failed to create fonts dir");
    fs::create_dir_all(base.join("assets/images")).expect("Failed to create images dir");
    fs::create_dir_all(base.join("assets/files")).expect("Failed to create files dir");
    fs::create_dir_all(base.join("error")).expect("Failed to create error dir");
    fs::create_dir_all(base.join("views")).expect("Failed to create views dir");
    fs::create_dir_all(base.join("applets")).expect("Failed to create applets dir");
    fs::create_dir_all(base.join("cms-content")).expect("Failed to create cms-content dir");
    
    temp_dir
}

/// Test content structure creation
#[test]
fn test_content_structure_creation() {
    let temp_dir = create_test_content_structure();
    let base = temp_dir.path();
    
    assert!(base.join("assets/js").exists());
    assert!(base.join("assets/css").exists());
    assert!(base.join("assets/fonts").exists());
    assert!(base.join("assets/images").exists());
    assert!(base.join("assets/files").exists());
    assert!(base.join("error").exists());
    assert!(base.join("views").exists());
    assert!(base.join("applets").exists());
    assert!(base.join("cms-content").exists());
}

/// Test JavaScript file discovery
#[test]
fn test_javascript_file_discovery() {
    let temp_dir = create_test_content_structure();
    let js_dir = temp_dir.path().join("assets/js");
    
    // Create test JS files
    File::create(js_dir.join("app.js"))
        .and_then(|mut f| f.write_all(b"console.log('test');"))
        .expect("Failed to create JS file");
    
    File::create(js_dir.join("utils.js"))
        .and_then(|mut f| f.write_all(b"export function util() {}"))
        .expect("Failed to create JS file");
    
    // Verify files exist
    assert!(js_dir.join("app.js").exists());
    assert!(js_dir.join("utils.js").exists());
    
    // Count JS files
    let js_files: Vec<_> = walkdir::WalkDir::new(&js_dir)
        .min_depth(1)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .collect();
    
    assert_eq!(js_files.len(), 2);
}

/// Test CSS file discovery
#[test]
fn test_css_file_discovery() {
    let temp_dir = create_test_content_structure();
    let css_dir = temp_dir.path().join("assets/css");
    
    // Create test CSS files
    File::create(css_dir.join("main.css"))
        .and_then(|mut f| f.write_all(b"body { margin: 0; }"))
        .expect("Failed to create CSS file");
    
    File::create(css_dir.join("theme.css"))
        .and_then(|mut f| f.write_all(b".theme { color: blue; }"))
        .expect("Failed to create CSS file");
    
    // Verify files exist
    assert!(css_dir.join("main.css").exists());
    assert!(css_dir.join("theme.css").exists());
    
    // Count CSS files
    let css_files: Vec<_> = walkdir::WalkDir::new(&css_dir)
        .min_depth(1)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .collect();
    
    assert_eq!(css_files.len(), 2);
}

/// Test image file discovery
#[test]
fn test_image_file_discovery() {
    let temp_dir = create_test_content_structure();
    let images_dir = temp_dir.path().join("assets/images");
    
    // Create test image files (empty for test purposes)
    File::create(images_dir.join("logo.png"))
        .and_then(|mut f| f.write_all(b"fake png data"))
        .expect("Failed to create image file");
    
    File::create(images_dir.join("banner.jpg"))
        .and_then(|mut f| f.write_all(b"fake jpg data"))
        .expect("Failed to create image file");
    
    // Verify files exist
    assert!(images_dir.join("logo.png").exists());
    assert!(images_dir.join("banner.jpg").exists());
}

/// Test nested content structure
#[test]
fn test_nested_content_structure() {
    let temp_dir = create_test_content_structure();
    let views_dir = temp_dir.path().join("views");
    
    // Create nested view structure
    let home_view = views_dir.join("home");
    let about_view = views_dir.join("about");
    
    fs::create_dir_all(&home_view).expect("Failed to create home view");
    fs::create_dir_all(&about_view).expect("Failed to create about view");
    
    // Create index files
    File::create(home_view.join("index.html"))
        .and_then(|mut f| f.write_all(b"<h1>Home</h1>"))
        .expect("Failed to create index.html");
    
    File::create(about_view.join("index.html"))
        .and_then(|mut f| f.write_all(b"<h1>About</h1>"))
        .expect("Failed to create index.html");
    
    // Verify structure
    assert!(home_view.join("index.html").exists());
    assert!(about_view.join("index.html").exists());
}

/// Test _files directory handling
#[test]
fn test_files_directory_handling() {
    let temp_dir = create_test_content_structure();
    let view_dir = temp_dir.path().join("views/product");
    let files_dir = view_dir.join("_files");
    
    fs::create_dir_all(&files_dir).expect("Failed to create _files dir");
    
    // Add assets to _files
    File::create(files_dir.join("asset1.pdf"))
        .and_then(|mut f| f.write_all(b"fake pdf"))
        .expect("Failed to create asset");
    
    File::create(files_dir.join("asset2.zip"))
        .and_then(|mut f| f.write_all(b"fake zip"))
        .expect("Failed to create asset");
    
    assert!(files_dir.join("asset1.pdf").exists());
    assert!(files_dir.join("asset2.zip").exists());
}

/// Test config.json file structure
#[test]
fn test_config_json_structure() {
    let temp_dir = create_test_content_structure();
    let view_dir = temp_dir.path().join("views/test");
    fs::create_dir_all(&view_dir).expect("Failed to create view dir");
    
    let config_content = r#"{
        "override": {
            "title": "template",
            "footer": "append"
        }
    }"#;
    
    File::create(view_dir.join("config.json"))
        .and_then(|mut f| f.write_all(config_content.as_bytes()))
        .expect("Failed to create config.json");
    
    // Parse and verify
    let config_file = std::fs::read_to_string(view_dir.join("config.json"))
        .expect("Failed to read config");
    
    let parsed: serde_json::Value = serde_json::from_str(&config_file)
        .expect("Failed to parse config");
    
    assert!(parsed.get("override").is_some());
}

/// Test hidden files are filtered
#[test]
fn test_hidden_files_filtered() {
    let temp_dir = create_test_content_structure();
    let js_dir = temp_dir.path().join("assets/js");
    
    // Create visible and hidden files
    File::create(js_dir.join("visible.js"))
        .and_then(|mut f| f.write_all(b"visible"))
        .expect("Failed to create visible file");
    
    File::create(js_dir.join(".hidden.js"))
        .and_then(|mut f| f.write_all(b"hidden"))
        .expect("Failed to create hidden file");
    
    File::create(js_dir.join(".DS_Store"))
        .and_then(|mut f| f.write_all(b"system file"))
        .expect("Failed to create system file");
    
    // Apply filter
    let is_not_hidden = |entry: &walkdir::DirEntry| -> bool {
        entry
            .file_name()
            .to_str()
            .map(|s| !s.starts_with('.'))
            .unwrap_or(false)
    };
    
    let visible_files: Vec<_> = walkdir::WalkDir::new(&js_dir)
        .min_depth(1)
        .into_iter()
        .filter_entry(|e| is_not_hidden(e))
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .collect();
    
    assert_eq!(visible_files.len(), 1, "Should only find visible.js");
}

/// Test file extension detection
#[test]
fn test_file_extension_detection() {
    let test_files = vec![
        ("app.js", "js"),
        ("style.css", "css"),
        ("image.png", "png"),
        ("doc.pdf", "pdf"),
        ("index.html", "html"),
        ("data.json", "json"),
    ];
    
    for (filename, expected_ext) in test_files {
        let parts: Vec<&str> = filename.split('.').collect();
        let ext = parts.last().unwrap();
        assert_eq!(*ext, expected_ext, "Extension mismatch for {}", filename);
    }
}

/// Test error directory structure
#[test]
fn test_error_directory_structure() {
    let temp_dir = create_test_content_structure();
    let error_dir = temp_dir.path().join("error");
    
    // Create error pages
    for code in &["404", "500", "403"] {
        let error_page_dir = error_dir.join(code);
        fs::create_dir_all(&error_page_dir).expect("Failed to create error dir");
        
        File::create(error_page_dir.join("index.html"))
            .and_then(|mut f| f.write_all(format!("<h1>Error {}</h1>", code).as_bytes()))
            .expect("Failed to create error page");
    }
    
    assert!(error_dir.join("404/index.html").exists());
    assert!(error_dir.join("500/index.html").exists());
    assert!(error_dir.join("403/index.html").exists());
}

/// Test CMS content structure
#[test]
fn test_cms_content_structure() {
    let temp_dir = create_test_content_structure();
    let cms_dir = temp_dir.path().join("cms-content");
    
    // Create CMS article structure
    let article_dir = cms_dir.join("article-1");
    fs::create_dir_all(&article_dir).expect("Failed to create article dir");
    
    File::create(article_dir.join("index.html"))
        .and_then(|mut f| f.write_all(b"<article>Content</article>"))
        .expect("Failed to create article");
    
    File::create(article_dir.join("meta.json"))
        .and_then(|mut f| f.write_all(b"{\"title\": \"Article 1\"}"))
        .expect("Failed to create meta");
    
    assert!(article_dir.join("index.html").exists());
    assert!(article_dir.join("meta.json").exists());
}

/// Test applet structure
#[test]
fn test_applet_structure() {
    let temp_dir = create_test_content_structure();
    let applets_dir = temp_dir.path().join("applets");
    
    // Create applet
    let calculator_dir = applets_dir.join("calculator");
    fs::create_dir_all(&calculator_dir).expect("Failed to create applet dir");
    
    File::create(calculator_dir.join("index.html"))
        .and_then(|mut f| f.write_all(b"<div id='calculator'></div>"))
        .expect("Failed to create applet HTML");
    
    File::create(calculator_dir.join("logic.json"))
        .and_then(|mut f| f.write_all(b"{\"type\": \"calculator\"}"))
        .expect("Failed to create applet logic");
    
    assert!(calculator_dir.join("index.html").exists());
    assert!(calculator_dir.join("logic.json").exists());
}

/// Test multiple file types in same directory
#[test]
fn test_mixed_file_types() {
    let temp_dir = tempfile::tempdir().expect("Failed to create temp dir");
    let base = temp_dir.path();
    
    // Create various file types
    File::create(base.join("doc.html")).expect("Failed to create HTML");
    File::create(base.join("data.json")).expect("Failed to create JSON");
    File::create(base.join("style.css")).expect("Failed to create CSS");
    File::create(base.join("script.js")).expect("Failed to create JS");
    File::create(base.join("readme.txt")).expect("Failed to create TXT");
    
    let files: Vec<_> = walkdir::WalkDir::new(base)
        .min_depth(1)
        .into_iter()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file())
        .collect();
    
    assert_eq!(files.len(), 5, "Should find all file types");
}

/// Test path traversal depth limit
#[test]
fn test_depth_limit() {
    let temp_dir = tempfile::tempdir().expect("Failed to create temp dir");
    let base = temp_dir.path();
    
    // Create deep nested structure
    let deep_path = base
        .join("l1")
        .join("l2")
        .join("l3")
        .join("l4")
        .join("l5")
        .join("l6");
    
    fs::create_dir_all(&deep_path).expect("Failed to create deep structure");
    File::create(deep_path.join("deep.txt")).expect("Failed to create file");
    
    // Test with max_depth of 5 (matching library's max_depth)
    let limited: Vec<_> = walkdir::WalkDir::new(base)
        .max_depth(5)
        .into_iter()
        .filter_map(|e| e.ok())
        .collect();
    
    let unlimited: Vec<_> = walkdir::WalkDir::new(base)
        .into_iter()
        .filter_map(|e| e.ok())
        .collect();
    
    assert!(limited.len() < unlimited.len(), "Depth limit should reduce entries");
}

/// Test empty directory behavior
#[test]
fn test_empty_directories() {
    let temp_dir = create_test_content_structure();
    let empty_dir = temp_dir.path().join("views/empty");
    fs::create_dir_all(&empty_dir).expect("Failed to create empty dir");
    
    let entries: Vec<_> = walkdir::WalkDir::new(&empty_dir)
        .min_depth(1)
        .into_iter()
        .filter_map(|e| e.ok())
        .collect();
    
    assert_eq!(entries.len(), 0, "Empty directory should have no entries");
}

/// Test index.html naming convention
#[test]
fn test_index_html_convention() {
    let temp_dir = create_test_content_structure();
    let view_dir = temp_dir.path().join("views/page");
    fs::create_dir_all(&view_dir).expect("Failed to create view dir");
    
    // Create index.html and other HTML files
    File::create(view_dir.join("index.html"))
        .and_then(|mut f| f.write_all(b"<main>Main Content</main>"))
        .expect("Failed to create index.html");
    
    File::create(view_dir.join("sidebar.html"))
        .and_then(|mut f| f.write_all(b"<aside>Sidebar</aside>"))
        .expect("Failed to create sidebar.html");
    
    assert!(view_dir.join("index.html").exists());
    assert!(view_dir.join("sidebar.html").exists());
    
    // Verify naming convention - index.html should map to main_content
    let index_file = view_dir.join("index.html");
    let filename = index_file.file_name().unwrap().to_str().unwrap();
    let name_parts: Vec<&str> = filename.split('.').collect();
    let name = name_parts.first().unwrap();
    
    assert_eq!(*name, "index", "Should identify index file");
}




