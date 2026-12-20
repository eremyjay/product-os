//! Template management and database operations

use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::str::FromStr;
use std::sync::Arc;
use product_os_content::{ProductOSContentTemplate, ProductOSContentFormat};
use product_os_store::{ProductOSRelationalStore, ProductOSRelationalObject, Action, ProductOSStoreError, Target};
use product_os_utilities::ProductOSUtilities;
use product_os_log_trace::LogTrace;
use crate::{events, logging};

/// The default site template identifier (hardcoded UUID)
/// 
/// # Safety
/// This UUID is a valid compile-time constant, so `unwrap()` is safe when parsing it.
pub const DEFAULT_TEMPLATE_ID: &str = "49ec21a5-ebb4-4a61-bcab-531d972dd466";

/// Standard HTML5 layout template with Product OS placeholders
pub const DEFAULT_SITE_LAYOUT: &str = r#"
        <!DOCTYPE html>
        <html prefix="og: http://ogp.me/ns#">
            <head>
            <title> #{title} </title>
            #{meta}
            #{links}

            #{sources}

            <style>
                #{styles}
            </style>

            #{tracking}

            </head>

            <body id="body">
                <div id="product-os-header" class="product-os-header">
                    <div id="navigation">
                        <div id="navigation-left">
                            #{navigation}
                        </div>
                        <div id="navigation-right">
                            #{menu}
                        </div>
                    <div class="navigation-image-container">
                        <div class="lds-circle"><div></div></div></div>
                    </div>
                </div>

                <div id="product-os-content" class="product-os-content">
                    #{main_content}
                </div>

                <div id="product-os-footer" class="product-os-footer">
                    #{footer}
                </div>
            </body>
        </html>
        "#;

/// Template element file mappings relative to current working directory
const TEMPLATE_ELEMENTS: &[(&str, &str)] = &[
    ("title", "/../../content/templates/title.html"),
    ("meta", "/../../content/templates/meta.html"),
    ("links", "/../../content/templates/links.html"),
    ("styles", "/../../content/templates/styles.css"),
    ("sources", "/../../content/templates/sources.html"),
    ("scripts", "/../../content/templates/scripts.js"),
    ("tracking", "/../../content/templates/tracking.html"),
    ("navigation", "/../../content/templates/navigation.html"),
    ("menu", "/../../content/templates/menu.html"),
    ("footer", "/../../content/templates/footer.html"),
];

/// Adds template definitions to the database.
///
/// Creates a default site template with a standard HTML layout structure.
/// It reads template component files from the filesystem and combines them into a
/// complete template definition with configurable content elements.
///
/// The template includes placeholders for:
/// - title: Page title
/// - meta: Meta tags
/// - links: Link tags (stylesheets, etc.)
/// - sources: Script sources
/// - styles: Inline styles
/// - tracking: Tracking scripts
/// - navigation: Navigation menu
/// - menu: Additional menu
/// - footer: Footer content
/// - `main_content`: Primary page content
///
/// # Arguments
///
/// * `store` - Database store for template persistence
/// * `add_templates` - Whether to actually add templates (false skips operation)
///
/// # Template Files
///
/// Expects template component files at paths defined in `TEMPLATE_ELEMENTS`.
///
/// # Errors
///
/// Returns error if template files cannot be read or database operation fails.
pub async fn add_templates_to_database(
    store: Arc<ProductOSRelationalStore>,
    add_templates: bool,
) -> Result<(), ProductOSStoreError> {
    add_templates_to_database_with_log_trace(store, add_templates, &LogTrace::noop()).await
}

pub async fn add_templates_to_database_with_log_trace(
    store: Arc<ProductOSRelationalStore>,
    add_templates: bool,
    log_trace: &LogTrace,
) -> Result<(), ProductOSStoreError> {
    if !add_templates {
        return Ok(());
    }

    let mut default_content_settings = HashMap::new();
    let mut default_content_elements = serde_json::Map::new();

    let current_working_directory = ProductOSUtilities::get_current_working_dir();

    // Build paths for all template elements
    for (key, relative_path) in TEMPLATE_ELEMENTS {
        let mut path = current_working_directory.clone();
        path.push_str(relative_path);
        default_content_settings.insert((*key).to_string(), path);
    }

    // Read all template element files
    for (key, path) in default_content_settings {
        match File::open(&path) {
            Ok(mut file) => {
                let mut content = String::new();
                match file.read_to_string(&mut content) {
                    Ok(_) => {
                        default_content_elements.insert(key, serde_json::Value::String(content));
                    }
                    Err(error) => {
                        logging::io_failed(log_trace, "template_read", Some(&error));
                        return Err(ProductOSStoreError::ConnectionError(
                            "Error reading file for content".to_string(),
                        ))
                    }
                }
            }
            Err(error) => {
                logging::io_failed(log_trace, "template_open", Some(&error));
                return Err(ProductOSStoreError::ConnectionError(format!(
                    "Error getting path for content: {path:?}"
                )))
            }
        }
    }

    // Create the template object
    let default_site_template = ProductOSContentTemplate {
        // Safety: DEFAULT_TEMPLATE_ID is a valid compile-time constant UUID
        #[allow(clippy::unwrap_used)]
        identifier: uuid::Uuid::from_str(DEFAULT_TEMPLATE_ID).unwrap(),
        content_type: "text/html".to_string(),
        layout: serde_json::Value::String(DEFAULT_SITE_LAYOUT.to_string()),
        default_content_elements,
        format: ProductOSContentFormat::Text,
    };

    // Upsert to database
    match store
        .upsert(&default_site_template.relational_upsert(
            Target::Column("identifier".to_string()),
            Action::DoUpdateIfExists,
        ))
        .await
    {
        Ok(_) => {
            logging::emit_stage(log_trace, "templates");
            Ok(())
        }
        Err(e) => {
            logging::store_failed(log_trace, &events::CONTENT_WRITE_FAILED, "template_write", &e);
            Err(e)
        }
    }
}

