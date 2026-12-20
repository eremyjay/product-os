//! Content management for views, applets, CMS content, and error pages

use crate::assets::add_files_to_database_with_log_trace;
use crate::assets::DEFAULT_SITE_ID;
use crate::templates::DEFAULT_TEMPLATE_ID;
use crate::utils::is_directory;
use crate::{events, logging};
use product_os_content::{
    ProductOSContentAsset, ProductOSContentAssetType, ProductOSContentFormat,
    ProductOSContentMediaType, ProductOSContentOverrideType, ProductOSContentWorkflowState,
};
use product_os_log_trace::LogTrace;
use product_os_security::{RandomGenerator, RandomGeneratorTemplate};
use product_os_store::chrono::Utc;
use product_os_store::{
    Action, ProductOSRelationalObject, ProductOSRelationalStore, ProductOSStoreError, Target,
};
use product_os_utilities::ProductOSUtilities;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::str::FromStr;
use std::sync::Arc;

/// Maximum traversal depth for directory walking
const MAX_DIRECTORY_DEPTH: usize = 5;

/// Reference ID length
const REFERENCE_ID_LENGTH: usize = 10;

/// Special directory name for associated assets
const FILES_DIR_NAME: &str = "_files";

/// Adds structured content (views, applets, CMS, errors) to the database.
///
/// Processes directory-based content where each directory represents
/// a content item containing HTML, JSON, and optionally a `_files` subdirectory
/// for associated assets.
///
/// # Content Structure
///
/// Each content directory can contain:
/// - `index.html` - Main content (maps to `main_content` element)
/// - `*.html` - Additional HTML elements
/// - `config.json` - Configuration for template overrides
/// - `*.json` - Block content (structured data)
/// - `_files/` - Associated asset files
///
/// # Arguments
///
/// * `store` - Database store for content persistence
/// * `random_generator` - Random generator for reference IDs
/// * `asset_type` - Type of content asset (View, Applet, Content, Error)
/// * `content_path` - URL path prefix for content access
/// * `base_path` - File system base path
/// * `base_relative` - Whether `base_path` is relative to current working directory
/// * `add_content` - Whether to actually add content (false skips operation)
/// * `include_root` - Whether to include root directory itself (for CMS content)
///
/// # Errors
///
/// Returns error if directory cannot be traversed, file cannot be read or parsed,
/// or database operation fails.
#[allow(clippy::too_many_arguments)]
pub async fn add_content_to_database(
    store: Arc<ProductOSRelationalStore>,
    random_generator: &mut RandomGenerator,
    asset_type: ProductOSContentAssetType,
    content_path: String,
    base_path: String,
    base_relative: bool,
    add_content: bool,
    include_root: bool,
) -> Result<(), ProductOSStoreError> {
    add_content_to_database_with_log_trace(
        store,
        random_generator,
        asset_type,
        content_path,
        base_path,
        base_relative,
        add_content,
        include_root,
        &LogTrace::noop(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn add_content_to_database_with_log_trace(
    store: Arc<ProductOSRelationalStore>,
    random_generator: &mut RandomGenerator,
    asset_type: ProductOSContentAssetType,
    content_path: String,
    base_path: String,
    base_relative: bool,
    add_content: bool,
    include_root: bool,
    log_trace: &LogTrace,
) -> Result<(), ProductOSStoreError> {
    if !add_content {
        return Ok(());
    }

    // Construct full base path
    let data_base_path = if base_relative {
        let mut path = ProductOSUtilities::get_current_working_dir();
        path.push_str(&base_path);
        path
    } else {
        base_path
    };

    let min_depth = usize::from(!include_root);

    // Walk directory tree looking for content directories
    let entries = walkdir::WalkDir::new(&data_base_path)
        .min_depth(min_depth)
        .max_depth(MAX_DIRECTORY_DEPTH)
        .follow_links(true)
        .into_iter()
        .filter_entry(is_directory);

    for entry in entries {
        let entry = entry.map_err(|e| {
            ProductOSStoreError::ConnectionError(format!("Failed to read data folder entry: {e:?}"))
        })?;

        let path = entry.path();
        if let Some(path_str) = path.to_str() {
            let last_dir = path_str.split('/').next_back().unwrap_or("");

            if last_dir == FILES_DIR_NAME {
                process_files_directory(
                    &store,
                    random_generator,
                    &content_path,
                    &data_base_path,
                    path_str,
                    log_trace,
                )
                .await?;
            } else {
                process_content_directory(
                    &store,
                    random_generator,
                    &asset_type,
                    &content_path,
                    &data_base_path,
                    path_str,
                    log_trace,
                )
                .await?;
            }
        }
    }

    Ok(())
}

/// Process a _files directory containing assets
async fn process_files_directory(
    store: &Arc<ProductOSRelationalStore>,
    random_generator: &mut RandomGenerator,
    content_path: &str,
    data_base_path: &str,
    path_str: &str,
    log_trace: &LogTrace,
) -> Result<(), ProductOSStoreError> {
    let data_path = path_str.replace(data_base_path, "");
    let mut data_full_path = String::from(content_path);
    data_full_path.push_str(&data_path);
    data_full_path.push_str("/assets/");
    data_full_path = data_full_path.replace(&format!("/{FILES_DIR_NAME}"), "");

    let mut data_content_path = String::from(path_str);
    data_content_path.push('/');

    add_files_to_database_with_log_trace(
        store.clone(),
        random_generator,
        ProductOSContentAssetType::Media(ProductOSContentMediaType::Unknown),
        data_full_path,
        data_content_path,
        false,
        true,
        log_trace,
    )
    .await
    .ok(); // Ignore errors from _files processing

    Ok(())
}

/// Process a content directory containing HTML/JSON content
async fn process_content_directory(
    store: &Arc<ProductOSRelationalStore>,
    random_generator: &mut RandomGenerator,
    asset_type: &ProductOSContentAssetType,
    content_path: &str,
    data_base_path: &str,
    path_str: &str,
    log_trace: &LogTrace,
) -> Result<(), ProductOSStoreError> {
    let data_path = path_str.replace(data_base_path, "");
    let mut data_full_path = String::from(content_path);
    data_full_path.push_str(&data_path);

    let mut data_content_path = String::from(data_base_path);
    data_content_path.push_str(&data_path);

    // Parse content files
    let (content_elements, content_element_template_overrides, content_type, format) =
        parse_content_directory(&data_content_path, log_trace)?;

    // Determine content kind
    let content_kind = match asset_type {
        ProductOSContentAssetType::Content => Some(ProductOSContentAssetType::Content),
        ProductOSContentAssetType::Source => Some(ProductOSContentAssetType::Source),
        ProductOSContentAssetType::Media(ref mt) => {
            Some(ProductOSContentAssetType::Media(mt.clone()))
        }
        ProductOSContentAssetType::View => Some(ProductOSContentAssetType::View),
        ProductOSContentAssetType::Applet => Some(ProductOSContentAssetType::Applet),
        ProductOSContentAssetType::Error(_) => {
            // Parse directory name as error code
            let code = data_path
                .trim_start_matches('/')
                .parse::<i16>()
                .unwrap_or(0);
            Some(ProductOSContentAssetType::Error(code))
        }
    };

    // Generate unique reference
    let reference = generate_unique_reference(store, random_generator, log_trace).await?;

    // Create content asset
    let data_page = ProductOSContentAsset {
        identifier: uuid::Uuid::new_v4(),
        // Safety: DEFAULT_SITE_ID is a valid compile-time constant UUID
        #[allow(clippy::unwrap_used)]
        site: uuid::Uuid::from_str(DEFAULT_SITE_ID).unwrap(),
        state: ProductOSContentWorkflowState::Live,
        reference,
        // Safety: DEFAULT_TEMPLATE_ID is a valid compile-time constant UUID
        #[allow(clippy::unwrap_used)]
        template: Some(uuid::Uuid::from_str(DEFAULT_TEMPLATE_ID).unwrap()),
        data: None,
        path: data_full_path,
        content_kind,
        content_type,
        markup: None,
        auth_app_id: None,
        scopes: None,
        content_elements,
        format,
        content_element_template_overrides,
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };

    // Upsert to database
    store
        .upsert(&data_page.relational_upsert(
            Target::Constraint("site_content_asset".to_string()),
            Action::DoUpdateIfExists,
        ))
        .await
        .map(|_| ())
        .map_err(|e| {
            logging::store_failed(
                log_trace,
                &events::CONTENT_WRITE_FAILED,
                "content_write",
                &e,
            );
            e
        })
}

/// Parse all content files in a directory
#[allow(clippy::type_complexity)]
fn parse_content_directory(
    data_content_path: &str,
    log_trace: &LogTrace,
) -> Result<
    (
        serde_json::Map<String, serde_json::Value>,
        HashMap<String, ProductOSContentOverrideType>,
        Option<String>,
        ProductOSContentFormat,
    ),
    ProductOSStoreError,
> {
    let mut content_elements = serde_json::Map::new();
    let mut content_element_template_overrides = HashMap::new();
    let mut content_type = Some("text/html".to_string());
    let mut format = ProductOSContentFormat::Text;

    let content_entries = walkdir::WalkDir::new(data_content_path)
        .min_depth(0)
        .max_depth(1)
        .follow_links(true)
        .into_iter()
        .filter_entry(|e| !e.file_name().to_str().map_or(false, |s| s.starts_with('.')));

    for content_entry in content_entries {
        let content_entry = content_entry.map_err(|e| {
            logging::io_failed(log_trace, "content_walk", e.io_error());
            ProductOSStoreError::ConnectionError(format!("Failed to read data folder entry: {e:?}"))
        })?;

        let metadata = match content_entry.metadata() {
            Ok(metadata) => metadata,
            Err(_) => {
                logging::ignored(log_trace, "content_metadata", "metadata_unavailable", "The entry metadata could not be read and the entry was skipped; check permissions and whether files changed during traversal. Import continued with an omission.", 1, true);
                continue;
            }
        };
        if metadata.is_file() {
            let path = content_entry.path();
            if let Some(content_file_path) = content_path_text(path, log_trace) {
                process_content_file(
                    content_file_path,
                    &mut content_elements,
                    &mut content_element_template_overrides,
                    &mut content_type,
                    &mut format,
                    log_trace,
                )?;
            }
        }
    }

    Ok((
        content_elements,
        content_element_template_overrides,
        content_type,
        format,
    ))
}

fn content_path_text<'a>(path: &'a std::path::Path, trace: &LogTrace) -> Option<&'a str> {
    let text = path.to_str();
    if text.is_none() {
        logging::ignored(trace, "content_path", "path_not_utf8", "The content entry path is not UTF-8 and was skipped; rename it to a supported path encoding. Import continued with an omission.", 1, true);
    }
    text
}

/// Process a single content file (HTML or JSON)
fn process_content_file(
    content_file_path: &str,
    content_elements: &mut serde_json::Map<String, serde_json::Value>,
    content_element_template_overrides: &mut HashMap<String, ProductOSContentOverrideType>,
    content_type: &mut Option<String>,
    format: &mut ProductOSContentFormat,
    log_trace: &LogTrace,
) -> Result<(), ProductOSStoreError> {
    let mut file = File::open(content_file_path).map_err(|error| {
        logging::io_failed(log_trace, "content_open", Some(&error));
        ProductOSStoreError::ConnectionError(format!(
            "No content defined for path: {content_file_path:?}"
        ))
    })?;

    let mut content = String::new();
    file.read_to_string(&mut content).map_err(|error| {
        logging::io_failed(log_trace, "content_read", Some(&error));
        ProductOSStoreError::ConnectionError("Error reading file for content".to_string())
    })?;

    // Parse filename
    let filename: Vec<&str> = content_file_path
        .split('/')
        .next_back()
        .unwrap_or("")
        .split('.')
        .collect();
    let file_type = filename.last().unwrap_or(&"").to_lowercase();
    let content_name = filename.first().unwrap_or(&"").to_lowercase();

    match file_type.as_str() {
        "html" => {
            *content_type = Some("text/html".to_string());
            *format = ProductOSContentFormat::Text;

            let key = if content_name == "index" {
                "main_content".to_string()
            } else {
                content_name
            };
            content_elements.insert(key, serde_json::Value::String(content));
        }
        "json" => {
            if content_name == "config" {
                parse_config_json(
                    &content,
                    content_element_template_overrides,
                    content_file_path,
                    log_trace,
                );
            } else {
                *content_type = Some("text/html".to_string());
                *format = ProductOSContentFormat::Block;

                match serde_json::Value::from_str(&content) {
                    Ok(block) => {
                        let key = if content_name == "index" {
                            "main_content".to_string()
                        } else {
                            content_name
                        };
                        content_elements.insert(key, block);
                    }
                    Err(error) => logging::json_ignored(log_trace, "content_block", &error),
                }
            }
        }
        _ => {
            logging::ignored(log_trace, "content_file", "extension_unsupported", "The text file extension is not handled by this content importer and the item was skipped; supported content files are HTML and JSON.", 1, false);
        }
    }

    Ok(())
}

/// Parse config.json for template overrides
fn parse_config_json(
    content: &str,
    content_element_template_overrides: &mut HashMap<String, ProductOSContentOverrideType>,
    _content_file_path: &str,
    log_trace: &LogTrace,
) {
    let config = match serde_json::Value::from_str(content) {
        Ok(config) => config,
        Err(error) => {
            logging::json_ignored(log_trace, "content_config", &error);
            return;
        }
    };
    let Some(object) = config.as_object() else {
        logging::ignored(log_trace, "content_config", "config_not_object", "Configuration must be a JSON object; this configuration was ignored and existing defaults remain in effect.", 1, true);
        return;
    };
    let Some(settings) = object.get("override") else {
        return;
    };
    let Some(fields) = settings.as_object() else {
        logging::ignored(log_trace, "content_config", "override_not_object", "The override configuration must be an object; its settings were ignored and existing defaults remain in effect.", 1, true);
        return;
    };
    let mut invalid_type = 0;
    let mut unsupported = 0;
    for (field, setting) in fields {
        let Some(value) = setting.as_str() else {
            invalid_type += 1;
            continue;
        };
        let kind = match value {
            "asset" => ProductOSContentOverrideType::Asset,
            "template" => ProductOSContentOverrideType::Template,
            "prepend" => ProductOSContentOverrideType::Prepend,
            "append" => ProductOSContentOverrideType::Append,
            _ => {
                unsupported += 1;
                continue;
            }
        };
        content_element_template_overrides.insert(field.clone(), kind);
    }
    if invalid_type > 0 {
        logging::ignored(log_trace, "content_config", "override_value_not_string", "Override entries with non-string values were ignored; valid entries were still applied. Check the configuration schema.", invalid_type, true);
    }
    if unsupported > 0 {
        logging::ignored(log_trace, "content_config", "override_value_unsupported", "Unknown override modes were ignored; valid entries were still applied. Supported modes are asset, template, prepend, and append.", unsupported, true);
    }
}

/// Generate a unique reference ID
async fn generate_unique_reference(
    store: &Arc<ProductOSRelationalStore>,
    random_generator: &mut RandomGenerator,
    log_trace: &LogTrace,
) -> Result<String, ProductOSStoreError> {
    loop {
        let reference = random_generator
            .get_random_alphanumeric(REFERENCE_ID_LENGTH)
            .to_uppercase();

        match store
            .get_one::<ProductOSContentAsset>(&ProductOSContentAsset::relational_query_basic(
                product_os_store::Fields::All,
                Some(product_os_store::Expression::EqualTo(
                    "reference".to_string(),
                    reference.clone(),
                )),
            ))
            .await
        {
            Ok(None) => return Ok(reference),
            Ok(Some(_)) => {}
            Err(e) => {
                logging::store_failed(
                    log_trace,
                    &events::REFERENCE_CHECK_FAILED,
                    "reference_lookup",
                    &e,
                );
                return Err(e);
            }
        }
    }
}

#[cfg(test)]
mod diagnostic_parser_tests {
    use super::*;
    #[test]
    fn diagnostic_config_shape_and_partial_overrides_are_visible() {
        let (_, trace, capture) = crate::logging::tests::fixture();
        let mut overrides = HashMap::new();
        for input in [
            "{",
            "PRIVATE_INVALID_JSON",
            "[]",
            r#"{"override": []}"#,
            r#"{"override":{"PRIVATE_VALID":"append","PRIVATE_BAD_TYPE":1,"PRIVATE_BAD_TYPE_2":null,"PRIVATE_UNKNOWN":"PRIVATE_MODE"}}"#,
        ] {
            parse_config_json(input, &mut overrides, "PRIVATE_PATH", &trace);
        }
        assert!(matches!(
            overrides.get("PRIVATE_VALID"),
            Some(ProductOSContentOverrideType::Append)
        ));
        assert_eq!(overrides.len(), 1);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 6);
        for (index, reason, count) in [
            (0, "json_truncated", "1"),
            (1, "json_syntax", "1"),
            (2, "config_not_object", "1"),
            (3, "override_not_object", "1"),
            (4, "override_value_not_string", "2"),
            (5, "override_value_unsupported", "1"),
        ] {
            assert_eq!(
                records[index].0,
                crate::events::OPERATION_DEGRADED.code.as_str()
            );
            assert!(records[index]
                .1
                .iter()
                .any(|(k, v)| k == "reason" && v == reason));
            assert!(records[index]
                .1
                .iter()
                .any(|(k, v)| k == "ignored_count" && v == count));
        }
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    #[test]
    fn diagnostic_content_files_preserve_skip_and_failure_outcomes() {
        let (_, trace, capture) = crate::logging::tests::fixture();
        let directory = tempfile::tempdir().unwrap();
        let mut elements = serde_json::Map::new();
        let mut overrides = HashMap::new();
        let mut content_type = None;
        let mut format = ProductOSContentFormat::Text;
        for (name, bytes, succeeds) in [
            ("PRIVATE_BLOCK.json", &b"{ PRIVATE_CONTENT"[..], true),
            ("PRIVATE_OTHER.txt", &b"PRIVATE_CONTENT"[..], true),
            ("PRIVATE_ENCODING.html", &b"\xff"[..], false),
        ] {
            let path = directory.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            assert_eq!(
                process_content_file(
                    path.to_str().unwrap(),
                    &mut elements,
                    &mut overrides,
                    &mut content_type,
                    &mut format,
                    &trace
                )
                .is_ok(),
                succeeds
            );
        }
        assert!(elements.is_empty());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 3);
        assert_eq!(
            records[0].0,
            crate::events::OPERATION_DEGRADED.code.as_str()
        );
        assert_eq!(records[1].0, crate::events::OPERATION_SKIPPED.code.as_str());
        assert_eq!(records[2].0, crate::events::OPERATION_FAILED.code.as_str());
        assert!(records[2]
            .1
            .iter()
            .any(|(k, v)| k == "reason" && v == "invalid_data"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
    #[cfg(unix)]
    #[test]
    fn diagnostic_non_utf8_content_path_is_skipped_visibly() {
        use std::os::unix::ffi::OsStringExt;
        let (_, trace, capture) = crate::logging::tests::fixture();
        let name = std::ffi::OsString::from_vec(b"PRIVATE_\xff.html".to_vec());
        let path = std::path::PathBuf::from(name);
        assert!(content_path_text(&path, &trace).is_none());
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 1);
        assert!(records[0]
            .1
            .iter()
            .any(|(k, v)| k == "reason" && v == "path_not_utf8"));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
}
