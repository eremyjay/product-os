//! # Product OS: Content Setup
//!
//! `product-os-content-setup` provides tooling to generate a content database based on
//! content defined on local disk. It scans directories for various content types (HTML,
//! CSS, JavaScript, images, fonts, etc.) and imports them into a relational database for
//! serving by the Product OS content system.
//!
//! ## Features
//!
//! - **Template Management**: Import and manage HTML templates with configurable elements
//! - **Asset Processing**: Handle JavaScript, CSS, fonts, images, and other static files
//! - **Content Organization**: Support for views, applets, and CMS content structures
//! - **Error Pages**: Custom error page setup (404, 500, etc.)
//! - **MIME Detection**: Automatic MIME type detection for files
//! - **Unique References**: Generate unique reference IDs for content items
//!
//! ## Cargo Features
//!
//! | Feature | Default | Description |
//! |---------|---------|-------------|
//! | `mime-detection` | Yes | Automatic MIME type detection via `mime-sniffer` and `mime_guess` |
//! | `full` | No | Alias that enables `mime-detection` |
//!
//! ## Quick Start
//!
//! ```ignore
//! use std::sync::Arc;
//! use product_os_content_setup::setup_site_content_async;
//! use product_os_content_setup::config::Content;
//! use product_os_store::ProductOSRelationalStore;
//!
//! #[tokio::main]
//! async fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     // Initialize configuration
//!     let config = Configuration::default();
//!     
//!     // Create database store
//!     let store = Arc::new(ProductOSRelationalStore::new().await?);
//!     
//!     // Setup site content
//!     setup_site_content_async(config, store).await?;
//!     
//!     Ok(())
//! }
//! ```
//!
//! ## Content Directory Structure
//!
//! The content setup expects a specific directory structure:
//!
//! ```text
//! content/
//! ├── assets/
//! │   ├── js/         # JavaScript files
//! │   ├── css/        # Stylesheets
//! │   ├── fonts/      # Font files
//! │   ├── images/     # Image files
//! │   └── files/      # Other static files
//! ├── error/          # Error pages (404/, 500/, etc.)
//! ├── views/          # View templates
//! ├── applets/        # Interactive applets
//! └── cms-content/    # CMS managed content
//! ```
//!
//! ## Configuration
//!
//! Content setup is configured through the `Configuration` object's `ContentSetup` section:
//!
//! - `base_path`: Root path for content files
//! - `add_templates`: Enable template import
//! - `add_javascript`: Enable JavaScript import
//! - `add_stylesheet`: Enable CSS import
//! - `add_fonts`: Enable font import
//! - `add_images`: Enable image import
//! - `add_files`: Enable general file import
//! - `add_error`: Enable error page import
//! - `add_views`: Enable view import
//! - `add_applets`: Enable applet import
//! - `add_cms`: Enable CMS content import
//!
//! ## Migration from v0.0.2
//!
//! If you're using the old `setup_site_content` function, migrate to `setup_site_content_async`:
//!
//! ```ignore
//! // Old (deprecated)
//! setup_site_content(config, store);
//!
//! // New (recommended)
//! setup_site_content_async(config, store).await?;
//! ```

#![warn(clippy::all, clippy::pedantic)]
#![allow(clippy::module_name_repetitions)] // Common pattern in Product OS
#![allow(clippy::missing_errors_doc)] // Errors are documented in main docs
#![allow(clippy::missing_panics_doc)] // Panics are intentional (unwrap on static UUIDs)

use std::str::FromStr;
use std::sync::Arc;
use product_os_content::{ProductOSContentSite, ProductOSContentAssetType, ProductOSContentMediaType};
use product_os_store::{ProductOSRelationalStore, ProductOSRelationalObject, Action, ProductOSStoreError, Target};
use product_os_security::RandomGenerator;
use product_os_log_trace::LogTrace;

// Module declarations
pub mod config;
pub mod error;
pub mod utils;
pub mod templates;
pub mod assets;
pub mod content;
pub mod security;
pub mod events;
mod logging;

// Re-export commonly used items
pub use error::ContentSetupError;

use assets::DEFAULT_SITE_ID;

/// Sets up site content in the database from local disk content.
///
/// **DEPRECATED**: Incorrectly uses `#[tokio::main]` which is not appropriate
/// for a library function. Use [`setup_site_content_async`] instead, which is the proper
/// async function that should be called from within an existing async context.
///
/// # Arguments
///
/// * `config` - The Product OS configuration containing content setup settings
/// * `store` - Arc-wrapped reference to the relational store for content persistence
///
/// # Example
///
/// ```ignore
/// // Don't use this - it's deprecated!
/// // Use setup_site_content_async instead
/// ```
///
/// # Migration
///
/// Replace:
/// ```ignore
/// setup_site_content(config, store);
/// ```
///
/// With:
/// ```ignore
/// setup_site_content_async(config, store).await;
/// ```
#[deprecated(
    since = "0.0.3",
    note = "Use `setup_site_content_async` instead. Incorrectly uses #[tokio::main] which is not appropriate for library functions."
)]
#[tokio::main]
pub async fn setup_site_content(
    config: crate::config::Content,
    store: Arc<ProductOSRelationalStore>,
) {
    let log_trace = LogTrace::noop();
    match internal_setup_site_content(config, store, &log_trace).await {
        Ok(()) => (), // The shared import path already emits completion.
        Err(_) => logging::emit(&log_trace, &events::SETUP_FAILED),
    }
}

/// Sets up site content in the database from local disk content (async version).
///
/// This is the preferred function for setting up site content. It should be called from
/// within an existing async runtime context (e.g., within a tokio runtime).
///
/// Scans configured directories for content files (HTML, CSS, JavaScript,
/// images, fonts, etc.) and imports them into the content database. It handles:
///
/// - Templates with default layouts
/// - Static assets (JavaScript, CSS, fonts, images, generic files)
/// - Error pages (404, 500, etc.)
/// - View templates
/// - Applets
/// - CMS content
///
/// # Arguments
///
/// * `config` - The Product OS configuration containing content setup settings
/// * `store` - Arc-wrapped reference to the relational store for content persistence
///
/// # Returns
///
/// Returns `Ok(())` on success, or a `ProductOSStoreError` if any operation fails.
///
/// # Errors
///
/// Returns an error if:
/// - Database operations fail
/// - File system operations fail
/// - Content directories are not accessible
/// - File reading fails
///
/// # Example
///
/// ```ignore
/// use std::sync::Arc;
/// use product_os_content_setup::setup_site_content_async;
/// use product_os_content_setup::config::Content;
/// use product_os_store::ProductOSRelationalStore;
///
/// #[tokio::main]
/// async fn main() {
///     let config = Configuration::default();
///     let store = Arc::new(ProductOSRelationalStore::new().await.unwrap());
///     
///     match setup_site_content_async(config, store).await {
///         Ok(_) => println!("Content setup complete"),
///         Err(e) => eprintln!("Content setup failed: {:?}", e),
///     }
/// }
/// ```
pub async fn setup_site_content_async(
    config: crate::config::Content,
    store: Arc<ProductOSRelationalStore>,
) -> Result<(), ProductOSStoreError> {
    setup_site_content_async_with_log_trace(config, store, LogTrace::noop()).await
}

/// Imports configured local content while emitting typed diagnostics through
/// the host-supplied event hook.
pub async fn setup_site_content_async_with_log_trace(
    config: crate::config::Content,
    store: Arc<ProductOSRelationalStore>,
    log_trace: LogTrace,
) -> Result<(), ProductOSStoreError> {
    internal_setup_site_content(config, store, &log_trace).await
}

/// Internal implementation of site content setup.
///
/// Coordinates the import of all content types from the filesystem into
/// the database. It creates a default site entry and then processes each content type
/// based on the configuration settings.
///
/// # Process Flow
///
/// 1. Creates/updates default site entry
/// 2. Imports templates (if enabled)
/// 3. Imports JavaScript files from assets/js/
/// 4. Imports CSS files from assets/css/
/// 5. Imports fonts from assets/fonts/
/// 6. Imports images from assets/images/
/// 7. Imports general files from assets/files/
/// 8. Imports error pages from error/
/// 9. Imports views from views/
/// 10. Imports applets from applets/
/// 11. Imports CMS content from cms-content/
///
/// # Arguments
///
/// * `config` - Product OS configuration with content setup settings
/// * `store` - Database store for content persistence
///
/// # Errors
///
/// Returns `ProductOSStoreError` if any database or file system operation fails.
#[allow(clippy::too_many_lines)]
async fn internal_setup_site_content(
    config: crate::config::Content,
    store: Arc<ProductOSRelationalStore>,
    log_trace: &LogTrace,
) -> Result<(), ProductOSStoreError> {
    // Each import gets its own operation ID while retaining the host's trace context.
    let scoped_trace = log_trace.clone().with_context(product_os_log_trace::EventContext {
        operation_id: Some(product_os_log_trace::Identifier(*uuid::Uuid::new_v4().as_bytes())),
        ..Default::default()
    });
    let log_trace = &scoped_trace;
    let mut stages = logging::ImportStages::new(log_trace);
    stages.enter("site");
    let mut random_generator = RandomGenerator::new(None);

    // Create default site entry
    let default_site = ProductOSContentSite {
        // Safety: DEFAULT_SITE_ID is a valid compile-time constant UUID
        #[allow(clippy::unwrap_used)]
        identifier: uuid::Uuid::from_str(DEFAULT_SITE_ID).unwrap(),
        domain: "localhost".to_string(),
        base_path: String::new(),
    };

    store
        .upsert(&default_site.relational_upsert(
            Target::Column("identifier".to_string()),
            Action::DoNothingIfExists,
        ))
        .await
        .map_err(|e| {
            logging::store_failed(log_trace, &events::CONTENT_WRITE_FAILED, "site_write", &e);
            e
        })?;

    let content_setup_config = &config.setup;
    let root_path = &content_setup_config.base_path;

    // Add templates
    stages.enter("templates");
    crate::templates::add_templates_to_database_with_log_trace(
        store.clone(),
        content_setup_config.add_templates,
        log_trace,
    )
        .await
        .map_err(|e| {
            logging::emit(log_trace, &events::SETUP_FAILED);
            e
        })?;

    // Add JavaScript files
    stages.enter("javascript");
    crate::assets::add_files_to_database_with_log_trace(
        store.clone(),
        &mut random_generator,
        ProductOSContentAssetType::Source,
        "/js/".to_string(),
        format!("{root_path}/assets/js/"),
        true,
        content_setup_config.add_javascript,
        log_trace,
    )
    .await
    .map_err(|e| {
            logging::emit(log_trace, &events::SETUP_FAILED);
        e
    })?;

    // Add CSS files
    stages.enter("stylesheet");
    crate::assets::add_files_to_database_with_log_trace(
        store.clone(),
        &mut random_generator,
        ProductOSContentAssetType::Source,
        "/css/".to_string(),
        format!("{root_path}/assets/css/"),
        true,
        content_setup_config.add_stylesheet,
        log_trace,
    )
    .await
    .map_err(|e| {
            logging::emit(log_trace, &events::SETUP_FAILED);
        e
    })?;

    // Add fonts
    stages.enter("fonts");
    crate::assets::add_files_to_database_with_log_trace(
        store.clone(),
        &mut random_generator,
        ProductOSContentAssetType::Media(ProductOSContentMediaType::Font),
        "/fonts/".to_string(),
        format!("{root_path}/assets/fonts/"),
        true,
        content_setup_config.add_fonts,
        log_trace,
    )
    .await
    .map_err(|e| {
            logging::emit(log_trace, &events::SETUP_FAILED);
        e
    })?;

    // Add images
    stages.enter("images");
    crate::assets::add_files_to_database_with_log_trace(
        store.clone(),
        &mut random_generator,
        ProductOSContentAssetType::Media(ProductOSContentMediaType::Image),
        "/images/".to_string(),
        format!("{root_path}/assets/images/"),
        true,
        content_setup_config.add_images,
        log_trace,
    )
    .await
    .map_err(|e| {
            logging::emit(log_trace, &events::SETUP_FAILED);
        e
    })?;

    // Add general files
    stages.enter("files");
    crate::assets::add_files_to_database_with_log_trace(
        store.clone(),
        &mut random_generator,
        ProductOSContentAssetType::Media(ProductOSContentMediaType::Unknown),
        "/".to_string(),
        format!("{root_path}/assets/files/"),
        true,
        content_setup_config.add_files,
        log_trace,
    )
    .await
    .map_err(|e| {
            logging::emit(log_trace, &events::SETUP_FAILED);
        e
    })?;

    // Add error pages
    stages.enter("error_pages");
    crate::content::add_content_to_database_with_log_trace(
        store.clone(),
        &mut random_generator,
        ProductOSContentAssetType::Error(0),
        "/error/".to_string(),
        format!("{root_path}/error/"),
        true,
        content_setup_config.add_error,
        false,
        log_trace,
    )
    .await
    .map_err(|e| {
            logging::emit(log_trace, &events::SETUP_FAILED);
        e
    })?;

    // Add views
    stages.enter("views");
    crate::content::add_content_to_database_with_log_trace(
        store.clone(),
        &mut random_generator,
        ProductOSContentAssetType::View,
        "/".to_string(),
        format!("{root_path}/views/"),
        true,
        content_setup_config.add_views,
        false,
        log_trace,
    )
    .await
    .map_err(|e| {
            logging::emit(log_trace, &events::SETUP_FAILED);
        e
    })?;

    // Add applets
    stages.enter("applets");
    crate::content::add_content_to_database_with_log_trace(
        store.clone(),
        &mut random_generator,
        ProductOSContentAssetType::Applet,
        "/".to_string(),
        format!("{root_path}/applets/"),
        true,
        content_setup_config.add_applets,
        false,
        log_trace,
    )
    .await
    .map_err(|e| {
            logging::emit(log_trace, &events::SETUP_FAILED);
        e
    })?;

    // Add CMS content
    stages.enter("cms");
    crate::content::add_content_to_database_with_log_trace(
        store.clone(),
        &mut random_generator,
        ProductOSContentAssetType::Content,
        "/".to_string(),
        format!("{root_path}/cms-content/"),
        true,
        content_setup_config.add_cms,
        true,
        log_trace,
    )
    .await
    .map_err(|e| {
            logging::emit(log_trace, &events::SETUP_FAILED);
        e
    })?;

    stages.finish_current(true);
    logging::emit_stage(log_trace, "complete");
    logging::emit(log_trace, &events::CONTENT_SETUP_COMPLETED);
    Ok(())
}
