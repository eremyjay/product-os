//! Asset and file management operations

use crate::utils::{is_not_hidden, normalize_mime_type};
use crate::{events, logging};
#[cfg(feature = "mime-detection")]
use mime_sniffer::MimeTypeSniffer;
use product_os_content::{
    ProductOSContentAsset, ProductOSContentAssetType, ProductOSContentFormat,
    ProductOSContentMediaType, ProductOSContentWorkflowState,
};
use product_os_log_trace::LogTrace;
use product_os_security::RandomGenerator;
use product_os_security::RandomGeneratorTemplate;
use product_os_store::chrono::Utc;
use product_os_store::{
    Action, ProductOSRelationalObject, ProductOSRelationalStore, ProductOSStoreError, Target,
};
use product_os_utilities::ProductOSUtilities;
use serde_json::Map;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::str::FromStr;
use std::sync::Arc;

/// The default site identifier (hardcoded UUID)
///
/// # Safety
/// This UUID is a valid compile-time constant, so `unwrap()` is safe when parsing it.
pub const DEFAULT_SITE_ID: &str = "2fc44c00-2979-48d1-8057-77ccb8248195";

/// Maximum traversal depth for directory walking
const MAX_DIRECTORY_DEPTH: usize = 5;

/// Length of generated reference IDs
const REFERENCE_ID_LENGTH: usize = 10;

/// Adds files and media assets to the database.
///
/// Recursively scans a directory for files and imports them into the
/// database as content assets. It handles MIME type detection, generates unique
/// reference IDs, and appropriately categorizes files by type.
///
/// # Process
///
/// 1. Constructs full file system path (with optional relative base)
/// 2. Walks directory tree (max depth 5, follows symlinks)
/// 3. Filters out hidden files (starting with '.')
/// 4. Reads each file's binary content
/// 5. Detects MIME type (via sniffing and extension)
/// 6. Generates unique reference ID
/// 7. Creates database entry with metadata
///
/// # Arguments
///
/// * `store` - Database store for content persistence
/// * `random_generator` - Random generator for reference IDs
/// * `content_kind` - Type of content asset (Source, Media, etc.)
/// * `content_path` - URL path prefix for content access
/// * `base_path` - File system base path
/// * `base_relative` - Whether `base_path` is relative to current working directory
/// * `add_files` - Whether to actually add files (false skips operation)
///
/// # MIME Type Detection
///
/// Uses two methods:
/// 1. Binary content sniffing (primary)
/// 2. File extension guessing (fallback)
///
/// Normalizes `application/javascript` to `text/javascript`.
///
/// For `Unknown` media types, automatically categorizes based on MIME prefix.
///
/// # Errors
///
/// Returns error if directory cannot be traversed, file cannot be read, or database operation fails.
pub async fn add_files_to_database(
    store: Arc<ProductOSRelationalStore>,
    random_generator: &mut RandomGenerator,
    content_kind: ProductOSContentAssetType,
    content_path: String,
    base_path: String,
    base_relative: bool,
    add_files: bool,
) -> Result<(), ProductOSStoreError> {
    add_files_to_database_with_log_trace(
        store,
        random_generator,
        content_kind,
        content_path,
        base_path,
        base_relative,
        add_files,
        &LogTrace::noop(),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn add_files_to_database_with_log_trace(
    store: Arc<ProductOSRelationalStore>,
    random_generator: &mut RandomGenerator,
    mut content_kind: ProductOSContentAssetType,
    content_path: String,
    base_path: String,
    base_relative: bool,
    add_files: bool,
    log_trace: &LogTrace,
) -> Result<(), ProductOSStoreError> {
    if !add_files {
        logging::ignored(log_trace, "asset_category", "configuration_disabled", "This asset category is disabled; no directory traversal or file writes were attempted.", 0, false);
        return Ok(());
    }
    let mut progress = logging::AssetProgress::new(log_trace);

    // Construct full base path
    let files_base_path = if base_relative {
        let mut path = ProductOSUtilities::get_current_working_dir();
        path.push_str(&base_path);
        path
    } else {
        base_path
    };

    // Walk directory tree
    let entries = walkdir::WalkDir::new(&files_base_path)
        .min_depth(1)
        .max_depth(MAX_DIRECTORY_DEPTH)
        .follow_links(true)
        .into_iter()
        .filter_entry(is_not_hidden);

    for entry in entries {
        progress.operation = "asset_walk";
        let entry = entry.map_err(|e| {
            logging::io_failed(log_trace, "asset_walk", e.io_error());
            progress.finish(true);
            ProductOSStoreError::ConnectionError(format!(
                "Failed to read files folder entry: {e:?}"
            ))
        })?;

        let path = entry.path();
        if let Some(path_str) = path.to_str() {
            progress.operation = "asset_metadata";
            if entry
                .metadata()
                .map_err(|e| {
                    logging::io_failed(log_trace, "asset_metadata", e.io_error());
                    progress.finish(true);
                    ProductOSStoreError::ConnectionError(format!("Failed to get metadata: {e:?}"))
                })?
                .is_file()
            {
                progress.observed_files = progress.observed_files.saturating_add(1);
                progress.operation = "asset_process";
                process_file(
                    &store,
                    random_generator,
                    &mut content_kind,
                    &content_path,
                    &files_base_path,
                    path_str,
                    log_trace,
                )
                .await
                .map_err(|error| {
                    progress.finish(true);
                    error
                })?;
                progress.processed = progress.processed.saturating_add(1);
            }
        } else {
            progress.skipped_paths = progress.skipped_paths.saturating_add(1);
            logging::ignored(log_trace, "asset_path", "path_not_utf8", "The asset entry path is not UTF-8 and was skipped before processing; check path encoding.", 1, true);
        }
    }

    progress.finish(false);

    Ok(())
}

/// Process a single file and add it to the database
async fn process_file(
    store: &Arc<ProductOSRelationalStore>,
    random_generator: &mut RandomGenerator,
    content_kind: &mut ProductOSContentAssetType,
    content_path: &str,
    files_base_path: &str,
    path_str: &str,
    log_trace: &LogTrace,
) -> Result<(), ProductOSStoreError> {
    // Extract filename
    let filename = path_str.split('/').next_back().unwrap_or("unknown");

    // Build content path
    let files_path = format!("{}{}", content_path, path_str.replace(files_base_path, ""));

    // Read file content
    let mut file = File::open(path_str).map_err(|error| {
        logging::io_failed(log_trace, "asset_open", Some(&error));
        ProductOSStoreError::ConnectionError(format!("Error opening file: {path_str}"))
    })?;

    let mut data = Vec::new();
    file.read_to_end(&mut data).map_err(|error| {
        logging::io_failed(log_trace, "asset_read", Some(&error));
        ProductOSStoreError::ConnectionError("Error reading file for content".to_string())
    })?;

    // Detect MIME type
    let content_type = detect_mime_type(&data, filename);

    // Update content kind for Unknown media types
    update_content_kind(content_kind, content_type.as_deref());

    // Generate unique reference
    let reference = generate_unique_reference(store, random_generator, log_trace).await?;

    // Create asset entry
    let files_page = ProductOSContentAsset {
        identifier: uuid::Uuid::new_v4(),
        // Safety: DEFAULT_SITE_ID is a valid compile-time constant UUID
        #[allow(clippy::unwrap_used)]
        site: uuid::Uuid::from_str(DEFAULT_SITE_ID).unwrap(),
        state: ProductOSContentWorkflowState::Live,
        reference,
        template: None,
        data: Some(data),
        format: ProductOSContentFormat::Binary,
        path: files_path,
        content_kind: Some(content_kind.clone()),
        content_type,
        markup: None,
        auth_app_id: None,
        scopes: None,
        content_elements: Map::new(),
        content_element_template_overrides: HashMap::new(),
        created_at: Utc::now(),
        updated_at: Utc::now(),
    };

    // Upsert to database
    store
        .upsert(&files_page.relational_upsert(
            Target::Constraint("site_content_asset".to_string()),
            Action::DoUpdateIfExists,
        ))
        .await
        .map(|_| ())
        .map_err(|e| {
            logging::store_failed(log_trace, &events::CONTENT_WRITE_FAILED, "asset_write", &e);
            e
        })
}

/// Detect MIME type using sniffing and extension guessing
fn detect_mime_type(data: &[u8], filename: &str) -> Option<String> {
    // Try sniffing first (if feature enabled)
    #[cfg(feature = "mime-detection")]
    let mut content_type = data.sniff_mime_type().map(std::string::ToString::to_string);

    #[cfg(not(feature = "mime-detection"))]
    let mut content_type: Option<String> = None;

    // Fall back to extension guessing (if feature enabled)
    #[cfg(feature = "mime-detection")]
    if content_type.is_none() {
        let guess = mime_guess::from_path(filename);
        content_type = guess.first_raw().map(std::string::ToString::to_string);
    }

    // Normalize
    content_type.map(|ct| normalize_mime_type(&ct))
}

/// Update content kind for Unknown media types based on MIME type
fn update_content_kind(content_kind: &mut ProductOSContentAssetType, content_type: Option<&str>) {
    if let ProductOSContentAssetType::Media(ProductOSContentMediaType::Unknown) = content_kind {
        if let Some(mime) = content_type {
            *content_kind = if mime.starts_with("image") {
                ProductOSContentAssetType::Media(ProductOSContentMediaType::Image)
            } else if mime.starts_with("video") {
                ProductOSContentAssetType::Media(ProductOSContentMediaType::Video)
            } else if mime.starts_with("audio") {
                ProductOSContentAssetType::Media(ProductOSContentMediaType::Audio)
            } else if mime.starts_with("font") {
                ProductOSContentAssetType::Media(ProductOSContentMediaType::Font)
            } else if mime.starts_with("text") {
                ProductOSContentAssetType::Media(ProductOSContentMediaType::Text)
            } else {
                ProductOSContentAssetType::Media(ProductOSContentMediaType::Binary)
            };
        }
    }
}

/// Generate a unique reference ID that doesn't already exist in the database
async fn generate_unique_reference(
    store: &Arc<ProductOSRelationalStore>,
    random_generator: &mut RandomGenerator,
    log_trace: &LogTrace,
) -> Result<String, ProductOSStoreError> {
    loop {
        let reference = random_generator
            .get_random_alphanumeric(REFERENCE_ID_LENGTH)
            .to_uppercase();

        // Check if reference already exists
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
            Ok(Some(_)) => {} // Reference exists, try again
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
