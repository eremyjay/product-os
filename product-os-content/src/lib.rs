//! # Product OS Content
//!
//! A content management system for serving dynamic and static content
//! through Product OS Server.
//!
//! ## Features
//!
//! - **Content Sites**: Multi-site support with domain-based routing
//! - **Templates**: Dynamic template system with variable substitution
//! - **Content Assets**: Rich content types including media, views, and error pages
//! - **Workflow States**: Draft, Sandbox, Live, and Archived states
//! - **Authentication**: Scope-based authentication for protected content
//! - **Caching**: Optional key-value cache integration for performance
//!
//! ## Cargo Features
//!
//! | Feature | Default | Description |
//! |---------|---------|-------------|
//! | `platform` | Yes | Full content platform with routing, auth, stores, and templates |
//! | `utils` | Yes | Content utilities (Markdown, HTML sanitization, expression evaluation) |
//! | `postgres_relational_store` | No | PostgreSQL backend (enables `platform`) |
//! | `sqlite_relational_store` | No | SQLite backend (enables `platform`) |
//!
//! ## Example
//!
//! ```rust,ignore
//! use product_os_content::ProductOSContentPlatform;
//! use product_os_store::ProductOSRelationalStore;
//! use std::sync::Arc;
//!
//! // Initialize content platform with stores
//! # async fn example(relational_store: Arc<ProductOSRelationalStore>) {
//! let platform = ProductOSContentPlatform::new(
//!     relational_store,
//!     None, // optional cache
//!     None, // optional controller
//!     "/auth".to_string(),
//! );
//! # }
//! ```

#[cfg(feature = "platform")]
use std::collections::{BTreeMap, HashMap};
use std::fmt::{Display, Formatter};
#[cfg(feature = "platform")]
use std::sync::Arc;

#[cfg(feature = "platform")]
use chrono::{DateTime, Utc};
#[cfg(feature = "platform")]
use parking_lot::Mutex;
#[cfg(feature = "platform")]
use product_os_router::shared::{
    Body, IntoResponse, Request, Response, ResponseBuilder, StatusCode,
};
#[cfg(feature = "platform")]
use product_os_router::ProductOSRouter;
#[cfg(feature = "platform")]
use product_os_security::RandomGeneratorTemplate;
#[cfg(feature = "platform")]
use product_os_store::{
    ProductOSKeyValueStore, ProductOSRelationalObject, ProductOSRelationalStore,
};
#[cfg(feature = "platform")]
use product_os_store_macros::ProductOSRelational;
#[cfg(feature = "platform")]
use serde::{Deserialize, Serialize};
#[cfg(feature = "platform")]
use uuid::Uuid;

#[cfg(feature = "platform")]
pub use async_trait::async_trait;

#[cfg(feature = "platform")]
mod content_handler;
#[cfg(any(feature = "platform", feature = "utils"))]
mod content_transform;
#[cfg(feature = "platform")]
pub mod events;
#[cfg(feature = "platform")]
mod relational_store;

#[cfg(feature = "utils")]
pub use content_transform::{transform_content, ProductOSContentOptions, TransformError};

#[cfg(feature = "platform")]
use product_os_capabilities::{Feature, RegistryFeature};
#[cfg(feature = "platform")]
use product_os_command_control::{Method, ProductOSController};
#[cfg(feature = "platform")]
use regex::Regex;
#[cfg(feature = "platform")]
use serde_json::{Map, Value};
#[cfg(feature = "platform")]
use std::sync::OnceLock;

#[cfg(feature = "platform")]
pub use relational_store::{setup_content_store, setup_content_store_with_log_trace};

#[cfg(feature = "platform")]
fn double_slash_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"//").unwrap())
}

#[cfg(feature = "platform")]
fn slash_end_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"/$").unwrap())
}

#[cfg(feature = "platform")]
fn double_dot_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[.][.]").unwrap())
}

#[cfg(feature = "platform")]
fn element_finder_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[#][{][a-zA-Z0-9_-]+[}]").unwrap())
}

#[cfg(feature = "platform")]
fn authentication_payload(token: &str, scopes: &str) -> Value {
    serde_json::json!({ "token": token, "scope": scopes })
}

#[cfg(feature = "platform")]
fn transform_failure(error: TransformError) -> ProductOSContentError {
    ProductOSContentError::Failure(match error {
        TransformError::ValueInvalid => ContentFailureKind::TransformValue,
        TransformError::FormatInvalid => ContentFailureKind::TransformFormat,
        TransformError::ExpressionError => ContentFailureKind::TransformExpression,
    })
}

mod failure;
pub use failure::ContentFailureKind;

/// Error types for content operations
///
/// Represents various failure modes in content processing, storage, and authentication.
#[derive(Debug)]
pub enum ProductOSContentError {
    /// Known failure category without request or content values.
    Failure(ContentFailureKind),
    /// Error occurred during store operations
    StoreError(String),
    /// Typed storage failure retained at the content lookup boundary.
    #[cfg(feature = "platform")]
    StorageFailure(product_os_store::ProductOSStoreError),
    /// Requested content does not exist
    DoesNotExist(String),
    /// Error during content processing or template rendering
    ProcessingError(String),
    /// Authentication or authorization failed
    AuthenticationError(String),
}

impl std::fmt::Display for ProductOSContentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProductOSContentError::Failure(kind) => write!(
                f,
                "content operation failed: {}",
                kind.diagnostic_detail().1
            ),
            ProductOSContentError::StoreError(m) => write!(f, "store error: {}", m),
            #[cfg(feature = "platform")]
            ProductOSContentError::StorageFailure(_) => {
                write!(f, "content storage operation failed")
            }
            ProductOSContentError::DoesNotExist(m) => write!(f, "does not exist: {}", m),
            ProductOSContentError::ProcessingError(m) => write!(f, "processing error: {}", m),
            ProductOSContentError::AuthenticationError(m) => {
                write!(f, "authentication error: {}", m)
            }
        }
    }
}

impl std::error::Error for ProductOSContentError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            #[cfg(feature = "platform")]
            Self::StorageFailure(error) => Some(error),
            _ => None,
        }
    }
}

/// Represents a content site with domain routing
///
/// A site defines the domain and base path for content delivery.
/// Multiple sites can be configured to serve different domains or subdomains.
///
/// # Fields
///
/// * `identifier` - Unique UUID for the site
/// * `domain` - The domain name (e.g., "example.com")
/// * `base_path` - Optional base path for all content under this site
#[cfg(feature = "platform")]
#[derive(Debug, Default, ProductOSRelational)]
pub struct ProductOSContentSite {
    #[primary_key]
    pub identifier: Uuid,

    pub domain: String,
    pub base_path: String,
}

/// Content template for dynamic page generation
///
/// Templates define the layout and default content elements that can be
/// combined with asset-specific content to generate complete pages.
///
/// # Fields
///
/// * `identifier` - Unique UUID for the template
/// * `content_type` - MIME type (e.g., "text/html", "application/json")
/// * `layout` - Template layout structure
/// * `default_content_elements` - Default values for template variables
/// * `format` - Content format (Text, Binary, or Block)
#[cfg(feature = "platform")]
#[derive(Debug, Default, ProductOSRelational)]
pub struct ProductOSContentTemplate {
    #[primary_key]
    pub identifier: Uuid,

    pub content_type: String, // e.g. text/html

    pub layout: Value,
    pub default_content_elements: Map<String, Value>, // {{field_name}}

    pub format: ProductOSContentFormat,
}

/// Markup format for content
///
/// Defines the markup language used for content that needs preprocessing.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "platform", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "platform", serde(tag = "markup"))]
pub enum ProductOSContentMarkup {
    /// Markdown format
    MarkDown,
}

impl Display for ProductOSContentMarkup {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        write!(f, "{:?}", self)
    }
}

/// Template override behavior for content elements
///
/// Determines how asset content is combined with template content.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "platform", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "platform", serde(tag = "override_type"))]
pub enum ProductOSContentOverrideType {
    /// Use only asset content, ignore template
    Asset,
    /// Use only template content, ignore asset
    Template,
    /// Append asset content after template content
    Append,
    /// Prepend asset content before template content
    Prepend,
}

impl Display for ProductOSContentOverrideType {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        write!(f, "{:?}", self)
    }
}

/// Content workflow state
///
/// Tracks the publication state of content assets.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "platform", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "platform", serde(tag = "state", content = "value"))]
#[derive(Default)]
pub enum ProductOSContentWorkflowState {
    /// Content is being drafted
    #[default]
    Draft,
    /// Content is in sandbox/staging environment
    Sandbox,
    /// Content is published and live
    Live,
    /// Content has been archived
    Archived,
    /// Custom workflow state
    Custom(String),
}

impl Display for ProductOSContentWorkflowState {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        write!(f, "{:?}", self)
    }
}

/// Type of content asset
///
/// Defines the role and media type of an asset in the content system.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "platform", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "platform", serde(tag = "type", content = "value"))]
pub enum ProductOSContentAssetType {
    /// Standard content page or resource
    Content,
    /// Source content
    Source,
    /// Media asset (image, video, audio, etc.)
    Media(ProductOSContentMediaType),
    /// Interactive applet
    Applet,
    /// View/template definition
    View,
    /// Error page with HTTP status code
    Error(i16),
}

impl Display for ProductOSContentAssetType {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        write!(f, "{:?}", self)
    }
}

/// Media type for content assets
///
/// Categorizes the media type of asset content.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "platform", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "platform", serde(tag = "type", content = "value"))]
pub enum ProductOSContentMediaType {
    /// Image content (PNG, JPEG, GIF, etc.)
    Image,
    /// Video content (MP4, WebM, etc.)
    Video,
    /// Audio content (MP3, WAV, etc.)
    Audio,
    /// Font files (TTF, WOFF, etc.)
    Font,
    /// Binary/application data
    Binary,
    /// Text-based content
    Text,
    /// Unknown media type
    Unknown,
}

impl Display for ProductOSContentMediaType {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        write!(f, "{:?}", self)
    }
}

/// Content format for processing
///
/// Determines how content is processed and served.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "platform", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "platform", serde(tag = "type", content = "value"))]
#[derive(Default)]
pub enum ProductOSContentFormat {
    /// Binary format (images, videos, files)
    Binary,
    /// Plain text format with template processing
    #[default]
    Text,
    /// Block/structured format (JSON, XML)
    Block,
}

impl Display for ProductOSContentFormat {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        write!(f, "{:?}", self)
    }
}

impl ProductOSContentFormat {
    /// Parses a string into a ProductOSContentFormat
    ///
    /// # Panics
    ///
    /// Panics if the string is not one of: "Binary", "Text", or "Block"
    ///
    /// # Deprecated
    ///
    /// Consider using `try_from_str` for non-panicking behavior or the `FromStr` trait
    #[allow(clippy::should_implement_trait)] // We implement FromStr below
    pub fn from_str(string: &str) -> ProductOSContentFormat {
        match string {
            "Binary" => ProductOSContentFormat::Binary,
            "Text" => ProductOSContentFormat::Text,
            "Block" => ProductOSContentFormat::Block,
            _ => panic!("Unknown content format: {}", string),
        }
    }

    /// Tries to parse a string into a ProductOSContentFormat
    ///
    /// Returns None if the string is not recognized
    pub fn try_from_str(string: &str) -> Option<ProductOSContentFormat> {
        match string {
            "Binary" => Some(ProductOSContentFormat::Binary),
            "Text" => Some(ProductOSContentFormat::Text),
            "Block" => Some(ProductOSContentFormat::Block),
            _ => None,
        }
    }
}

/// Implements the standard FromStr trait for ProductOSContentFormat
impl std::str::FromStr for ProductOSContentFormat {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "Binary" => Ok(ProductOSContentFormat::Binary),
            "Text" => Ok(ProductOSContentFormat::Text),
            "Block" => Ok(ProductOSContentFormat::Block),
            _ => Err(format!("Unknown content format: {}", s)),
        }
    }
}

/// A content asset in the system
///
/// Represents a single piece of content with its metadata, content, and routing information.
///
/// # Fields
///
/// * `identifier` - Unique UUID for the asset
/// * `site` - UUID of the parent site
/// * `state` - Workflow state (Draft, Sandbox, Live, Archived)
/// * `reference` - Human-readable reference/slug
/// * `template` - Optional template UUID to use for rendering
/// * `data` - Binary data for Binary format assets
/// * `content_elements` - Key-value pairs for template variable substitution
/// * `content_element_template_overrides` - Override behavior for each element
/// * `format` - Content format (Text, Block, or Binary)
/// * `path` - URL path for this asset
/// * `content_kind` - Type of asset (Content, View, Error, etc.)
/// * `content_type` - MIME type override
/// * `markup` - Optional markup preprocessing (e.g., Markdown)
/// * `auth_app_id` - Optional authentication app ID for protected content
/// * `scopes` - Optional required OAuth scopes as comma-separated string
/// * `created_at` - Creation timestamp
/// * `updated_at` - Last modification timestamp
#[cfg(feature = "platform")]
#[derive(Debug, ProductOSRelational)]
pub struct ProductOSContentAsset {
    pub identifier: Uuid,
    pub site: Uuid,

    pub state: ProductOSContentWorkflowState,

    pub reference: String,

    pub template: Option<Uuid>,

    pub data: Option<Vec<u8>>,
    pub content_elements: Map<String, Value>,
    pub content_element_template_overrides: HashMap<String, ProductOSContentOverrideType>,
    pub format: ProductOSContentFormat,

    pub path: String,
    pub content_kind: Option<ProductOSContentAssetType>,
    pub content_type: Option<String>, // e.g. text/html

    pub markup: Option<ProductOSContentMarkup>,

    pub auth_app_id: Option<String>,
    pub scopes: Option<String>,

    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[cfg(feature = "platform")]
impl Default for ProductOSContentAsset {
    fn default() -> Self {
        Self {
            identifier: Default::default(),
            site: Default::default(),
            state: ProductOSContentWorkflowState::Draft,
            reference: "".to_string(),
            template: None,
            data: None,
            format: ProductOSContentFormat::Text,
            path: "".to_string(),
            content_kind: None,
            content_type: None,
            markup: None,
            auth_app_id: None,
            scopes: None,
            content_elements: Default::default(),
            content_element_template_overrides: Default::default(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }
}

/// Analytics data for content assets
///
/// Tracks usage metrics for content assets.
///
/// # Fields
///
/// * `asset` - UUID of the tracked asset
/// * `requests` - Total number of HTTP requests
/// * `impressions` - Total number of views/impressions
/// * `likes` - Total number of likes or positive interactions
#[cfg(feature = "platform")]
#[derive(Debug, Default, ProductOSRelational)]
pub struct ProductOSContentAnalytics {
    pub asset: Uuid,

    pub requests: u32,
    pub impressions: u32,
    pub likes: u32,
}

/// The main content platform implementation
///
/// Manages content delivery, templating, and authentication integration.
///
/// # Fields
///
/// * `controller` - Optional command/control integration
/// * `content_store` - Relational store for content metadata
/// * `cache_store` - Optional key-value cache for performance
/// * `tag_generator` - Random generator for security tokens
/// * `auth_base_path` - Base path for authentication service
#[cfg(feature = "platform")]
pub struct ProductOSContentPlatform {
    controller: Option<Arc<Mutex<ProductOSController>>>,

    content_store: Arc<ProductOSRelationalStore>,
    cache_store: Option<Arc<ProductOSKeyValueStore>>,

    tag_generator: Arc<Mutex<product_os_security::RandomGenerator>>,

    auth_base_path: String,
    log_trace: product_os_log_trace::LogTrace,
}

#[cfg(feature = "platform")]
impl ProductOSContentPlatform {
    /// Creates a new content platform instance
    ///
    /// # Arguments
    ///
    /// * `relational_store` - Store for content metadata and relationships
    /// * `key_value_store` - Optional cache store for performance
    /// * `controller` - Optional command/control integration
    /// * `auth_base` - Base path for authentication service
    ///
    /// # Returns
    ///
    /// A new `ProductOSContentPlatform` instance
    pub fn new(
        relational_store: Arc<ProductOSRelationalStore>,
        key_value_store: Option<Arc<ProductOSKeyValueStore>>,
        controller: Option<Arc<Mutex<ProductOSController>>>,
        auth_base: String,
    ) -> Self {
        Self {
            content_store: relational_store,
            cache_store: key_value_store,

            controller,

            tag_generator: Arc::new(Mutex::new(product_os_security::RandomGenerator::new(None))),

            auth_base_path: auth_base,
            log_trace: product_os_log_trace::LogTrace::noop(),
        }
    }

    /// Sets the consumer-owned event hook used by this content platform.
    pub fn with_log_trace(mut self, log_trace: product_os_log_trace::LogTrace) -> Self {
        self.log_trace = log_trace;
        self
    }

    /// Returns the injected consumer-owned event hook.
    pub fn log_trace(&self) -> &product_os_log_trace::LogTrace {
        &self.log_trace
    }

    /// Generates and serves content based on the incoming HTTP request
    ///
    /// This is the main entry point for content delivery. It:
    /// 1. Parses the request URI to determine the site and path
    /// 2. Looks up the appropriate content asset
    /// 3. Validates authentication if required
    /// 4. Applies templates and variable substitution
    /// 5. Returns the rendered response
    ///
    /// # Arguments
    ///
    /// * `request` - The incoming HTTP request
    ///
    /// # Returns
    ///
    /// * `Ok(Response<Body>)` - Successfully generated content response
    /// * `Err(ProductOSContentError)` - Error occurred during content generation
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - The requested content does not exist
    /// - Authentication fails for protected content
    /// - Template processing fails
    /// - Database query fails
    pub async fn generate_content(
        &self,
        request: Request,
    ) -> Result<Response, ProductOSContentError> {
        let uri = request.uri();
        let domain = match uri.host() {
            None => match request.headers().get("host") {
                None => {
                    return Err(ProductOSContentError::Failure(
                        ContentFailureKind::HostMissing,
                    ))
                }
                Some(h) => {
                    let host_str = h.to_str().map_err(|_| {
                        ProductOSContentError::Failure(ContentFailureKind::HostEncoding)
                    })?;
                    let host_parts: Vec<&str> = host_str.split(":").collect();
                    let host = host_parts.first().ok_or_else(|| {
                        ProductOSContentError::Failure(ContentFailureKind::HostEmpty)
                    })?;
                    host.to_string()
                }
            },
            Some(dom) => dom.to_string(),
        };

        let original_path = request.uri().path();
        let path = ProductOSContentPlatform::get_path(original_path);

        let path_parts: Vec<&str> = path.split("/").collect();

        let mut regex_search_path = String::from("");
        for path_part in path_parts.clone() {
            if !path_part.is_empty() {
                let mut search_part = String::from("/(");
                search_part.push_str(path_part);
                search_part.push_str("|[:][a-zA-Z0-9_-]+)");

                regex_search_path.push_str(search_part.as_str());
            }
        }
        regex_search_path.push_str("/?");

        let lookup = if self.content_store.kind() == "sqlite" {
            use product_os_store::{DbValue, FromStoreRow, Statement};
            // Each recursive step compares one stored route segment with one
            // request segment; values are bound, never interpolated into SQL.
            let statement = Statement::new(
                r#"WITH RECURSIVE candidates(id, pattern_left, request_left) AS (
                    SELECT a.identifier,
                        CASE WHEN length(a.path) > 1 AND substr(a.path, -1) = '/'
                            THEN substr(a.path, 2, length(a.path) - 2)
                            ELSE substr(a.path, 2) END,
                        ?1
                    FROM ProductOSContentAssets AS a
                    JOIN ProductOSContentSites AS s ON a.site = s.identifier
                    WHERE s.domain = ?2 AND (a.path = '' OR substr(a.path, 1, 1) = '/')
                        AND instr(a.path, '//') = 0
                    UNION ALL
                    SELECT id,
                        CASE WHEN instr(pattern_left, '/') = 0 THEN ''
                            ELSE substr(pattern_left, instr(pattern_left, '/') + 1) END,
                        CASE WHEN instr(request_left, '/') = 0 THEN ''
                            ELSE substr(request_left, instr(request_left, '/') + 1) END
                    FROM candidates
                    WHERE pattern_left <> '' AND request_left <> '' AND (
                        substr(pattern_left, 1, instr(pattern_left || '/', '/') - 1)
                            = substr(request_left, 1, instr(request_left || '/', '/') - 1)
                        OR (
                            substr(pattern_left, 1, 1) = ':'
                            AND length(substr(pattern_left, 1, instr(pattern_left || '/', '/') - 1)) > 1
                            AND substr(pattern_left, 2, instr(pattern_left || '/', '/') - 2)
                                NOT GLOB '*[^a-zA-Z0-9_-]*'
                        )
                    )
                )
                SELECT a.* FROM candidates AS c
                JOIN ProductOSContentAssets AS a ON a.identifier = c.id
                WHERE c.pattern_left = '' AND c.request_left = '' LIMIT 1"#,
                [
                    DbValue::Text(
                        path_parts
                            .iter()
                            .copied()
                            .filter(|part| !part.is_empty())
                            .collect::<Vec<_>>()
                            .join("/"),
                    ),
                    DbValue::Text(domain.clone()),
                ],
            );
            self.content_store
                .query_statement(&statement)
                .await
                .and_then(|rows| {
                    rows.first()
                        .map(ProductOSContentAsset::from_store_row)
                        .transpose()
                })
        } else {
            self.content_store
                .get_one::<ProductOSContentAsset>(
                    &ProductOSContentAsset::relational_query_advanced(
                        product_os_store::Fields::AllInTables(vec![
                            "ProductOSContentAssets".to_string(),
                        ]),
                        Some(product_os_store::Join::InnerJoin(
                            product_os_store::Table::Table("ProductOSContentSites".to_string()),
                            "ProductOSContentAssets.site".to_string(),
                            "ProductOSContentSites.identifier".to_string(),
                        )),
                        Some(product_os_store::Expression::And(
                            Box::new(product_os_store::Expression::SimilarTo(
                                "path".to_string(),
                                regex_search_path,
                            )),
                            Box::new(product_os_store::Expression::EqualTo(
                                "ProductOSContentSites.domain".to_string(),
                                domain.to_string(),
                            )),
                        )),
                        None,
                        None,
                        None,
                    ),
                )
                .await
        };
        let authentication_need = match lookup {
            Ok(res) => match res {
                Some(asset) => match asset.auth_app_id.to_owned() {
                    None => Ok((asset, None)),
                    Some(_) => match asset.scopes.to_owned() {
                        None => Ok((asset, None)),
                        Some(scopes) => match request.headers().get("authorization") {
                            None => Err(ProductOSContentError::Failure(
                                ContentFailureKind::TokenMissing,
                            )),
                            Some(token) => Ok((asset, Some((token, scopes)))),
                        },
                    },
                },
                None => Err(ProductOSContentError::DoesNotExist(
                    "Page does not exist".to_string(),
                )),
            },
            Err(error) => Err(ProductOSContentError::StorageFailure(error)),
        };

        let authentication_check = match authentication_need {
            Ok((asset, authentication_values)) => match authentication_values {
                None => Ok(asset),
                Some((token, scopes)) => match &self.controller {
                    Some(controller_unlocked) => {
                        let token_string = token.to_str().map_err(|_| {
                            ProductOSContentError::Failure(ContentFailureKind::TokenEncoding)
                        })?;
                        let data = authentication_payload(token_string, &scopes);

                        let mut auth_path = self.auth_base_path.to_owned();
                        auth_path.push_str("/user/authenticate/verify");

                        let asker_result = match controller_unlocked
                            .try_lock_for(std::time::Duration::new(10, 0))
                        {
                            None => Err(ProductOSContentError::Failure(
                                ContentFailureKind::ControllerBusy,
                            )),
                            Some(controller) => controller
                                .find_feature_and_prepare_ask(
                                    "Authentication",
                                    auth_path.as_str(),
                                    Some(data),
                                    BTreeMap::new(),
                                    BTreeMap::new(),
                                    Method::POST,
                                )
                                .map_err(|_| {
                                    ProductOSContentError::Failure(
                                        ContentFailureKind::AuthenticationDispatch,
                                    )
                                }),
                        };

                        match asker_result {
                            Ok(ask) => match ask.ask().await {
                                Ok(_) => Ok(asset),
                                Err(_) => Err(ProductOSContentError::Failure(
                                    ContentFailureKind::AuthenticationResponse,
                                )),
                            },
                            Err(e) => Err(e),
                        }
                    }
                    None => Err(ProductOSContentError::Failure(
                        ContentFailureKind::ControllerMissing,
                    )),
                },
            },
            Err(e) => return Err(e),
        };

        match authentication_check {
            Ok(asset) => match asset.template {
                None => {
                    let content_type = match asset.content_type.to_owned() {
                        None => "application/octet-stream".to_string(),
                        Some(ct) => ct,
                    };

                    match asset.data {
                        None => {
                            let etag = self.tag_generator.lock().get_random_string(32);

                            match ResponseBuilder::default()
                                .status(StatusCode::OK)
                                .header("content-type", content_type)
                                .header("cache-control", "must-revalidate,max-age=3600")
                                .header("etag", etag)
                                .body(Body::empty())
                            {
                                Ok(res) => Ok(res),
                                Err(_) => Err(ProductOSContentError::Failure(
                                    ContentFailureKind::ResponseBuild,
                                )),
                            }
                        }
                        Some(data) => {
                            let etag = self.tag_generator.lock().get_random_string(32);

                            match ResponseBuilder::default()
                                .status(StatusCode::OK)
                                .header("content-type", content_type)
                                .header("cache-control", "must-revalidate,max-age=3600")
                                .header("etag", etag)
                                .body(Body::from(data))
                            {
                                Ok(res) => Ok(res),
                                Err(_) => Err(ProductOSContentError::Failure(
                                    ContentFailureKind::ResponseBuild,
                                )),
                            }
                        }
                    }
                }
                Some(_) => {
                    let etag = self.tag_generator.lock().get_random_string(32);

                    let mut content_identifier = String::new();
                    content_identifier.push_str("content_cache:");
                    content_identifier.push_str(path.as_str());

                    let mut content_type_identifier = String::new();
                    content_type_identifier.push_str("content_type_cache:");
                    content_type_identifier.push_str(path.as_str());

                    let (content, content_type) = match &self.cache_store {
                        None => {
                            match self
                                .construct_content_with_template(asset, path_parts)
                                .await
                            {
                                Ok((content, content_type)) => (content, content_type),
                                Err(e) => return Err(e),
                            }
                        }
                        Some(cache) => match cache.group_get(&content_identifier) {
                            Ok(content) => match cache.group_get(&content_type_identifier) {
                                Ok(content_type) => (content, content_type),
                                Err(_) => (content, String::from("text/html")),
                            },
                            Err(_) => {
                                match self
                                    .construct_content_with_template(asset, path_parts)
                                    .await
                                {
                                    Ok((content, content_type)) => {
                                        let _ =
                                            cache.group_set(&content_identifier, &content).is_ok();

                                        let _ = cache
                                            .group_set(&content_type_identifier, &content_type)
                                            .is_ok();

                                        (content, content_type)
                                    }
                                    Err(e) => return Err(e),
                                }
                            }
                        },
                    };

                    match ResponseBuilder::default()
                        .status(StatusCode::OK)
                        .header("content-type", content_type)
                        .header("cache-control", "must-revalidate,max-age=3600")
                        .header("etag", etag)
                        .body(Body::from(content))
                    {
                        Ok(res) => Ok(res),
                        Err(_) => Err(ProductOSContentError::Failure(
                            ContentFailureKind::ResponseBuild,
                        )),
                    }
                }
            },
            Err(e) => Err(e),
        }
    }

    fn get_path(original_path: &str) -> String {
        let mut path = original_path.to_string();

        if path.as_str() != "/" {
            path = double_slash_regex()
                .replace_all(path.as_str(), "")
                .to_string();
            path = slash_end_regex().replace_all(path.as_str(), "").to_string();
        }

        if !path.starts_with("/") {
            let temp_path = path.clone();
            path = String::from("/");
            path.push_str(temp_path.as_str());
        }

        path = double_dot_regex()
            .replace_all(path.as_str(), "")
            .to_string();

        path
    }

    async fn construct_content_with_template(
        &self,
        asset: ProductOSContentAsset,
        path_parts: Vec<&str>,
    ) -> Result<(String, String), ProductOSContentError> {
        match asset.template {
            None => Err(ProductOSContentError::Failure(
                ContentFailureKind::TemplateMissing,
            )),
            Some(template) => {
                let content_data = match self
                    .content_store
                    .get_one::<ProductOSContentTemplate>(
                        &ProductOSContentTemplate::relational_query_basic(
                            product_os_store::Fields::All,
                            Some(product_os_store::Expression::EqualTo(
                                "identifier".to_string(),
                                template.to_string(),
                            )),
                        ),
                    )
                    .await
                {
                    Ok(res) => match res {
                        Some(template) => Ok((asset, template)),
                        None => Err(ProductOSContentError::DoesNotExist(
                            "Page does not exist".to_string(),
                        )),
                    },
                    Err(error) => Err(ProductOSContentError::StorageFailure(error)),
                };

                match content_data {
                    Ok((asset, template)) => {
                        let mut path_variables = Map::new();
                        let mut template_path_parts = asset.path.split("/");

                        for path_value in path_parts {
                            match template_path_parts.next() {
                                None => {}
                                Some(part) => match part.strip_prefix(":") {
                                    None => (),
                                    Some(variable) => {
                                        path_variables.insert(
                                            variable.to_string(),
                                            Value::String(path_value.to_string()),
                                        );
                                    }
                                },
                            }
                        }

                        let mut content = match template.format {
                            ProductOSContentFormat::Binary => {
                                return Err(ProductOSContentError::Failure(
                                    ContentFailureKind::TemplateBinary,
                                ))
                            }
                            ProductOSContentFormat::Text => match template.layout {
                                Value::String(sl) => sl,
                                _ => {
                                    return Err(ProductOSContentError::Failure(
                                        ContentFailureKind::TemplateLayout,
                                    ))
                                }
                            },
                            ProductOSContentFormat::Block => {
                                return Err(ProductOSContentError::Failure(
                                    ContentFailureKind::TemplateLayout,
                                ))
                            }
                        };

                        for (element_type, content_element) in template.default_content_elements {
                            let mut regex_finder_string = r"[#][{]".to_string();
                            regex_finder_string.push_str(element_type.to_string().as_str());
                            regex_finder_string.push_str("[}]");

                            let mut finder_string = r"#{".to_string();
                            finder_string.push_str(element_type.to_string().as_str());
                            finder_string.push('}');

                            let regex_finder =
                                Regex::new(regex_finder_string.as_str()).map_err(|_| {
                                    ProductOSContentError::Failure(
                                        ContentFailureKind::ElementPattern,
                                    )
                                })?;

                            let content_element = match template.format {
                                ProductOSContentFormat::Binary => {
                                    return Err(ProductOSContentError::Failure(
                                        ContentFailureKind::ElementBinary,
                                    ))
                                }
                                ProductOSContentFormat::Text => match content_element {
                                    Value::String(ce) => ce,
                                    _ => {
                                        return Err(ProductOSContentError::Failure(
                                            ContentFailureKind::ElementShape,
                                        ))
                                    }
                                },
                                ProductOSContentFormat::Block => {
                                    return Err(ProductOSContentError::Failure(
                                        ContentFailureKind::ElementShape,
                                    ))
                                }
                            };

                            let element =
                                match asset.content_element_template_overrides.get(&element_type) {
                                    None => content_element.to_string(),
                                    Some(override_type) => match override_type {
                                        ProductOSContentOverrideType::Asset => finder_string,
                                        ProductOSContentOverrideType::Template => {
                                            content_element.to_string()
                                        }
                                        ProductOSContentOverrideType::Append => {
                                            let mut append_string = content_element;
                                            append_string.push('\n');
                                            append_string.push_str(finder_string.as_str());

                                            append_string
                                        }
                                        ProductOSContentOverrideType::Prepend => {
                                            let mut append_string = finder_string;
                                            append_string.push('\n');
                                            append_string.push_str(content_element.as_str());

                                            append_string
                                        }
                                    },
                                };

                            content = regex_finder
                                .replace_all(content.as_str(), element)
                                .to_string();
                        }

                        let mut rounds = 0;

                        let mut data_map = Map::new();
                        data_map
                            .insert("content".to_string(), Value::Object(asset.content_elements));
                        data_map.insert(
                            "contentFormat".to_string(),
                            Value::String(asset.format.to_string()),
                        );
                        let data = serde_json::Value::Object(data_map);

                        let mut options_map = Map::new();
                        options_map.insert("contentReplacements".to_string(), Value::Bool(true));
                        let options = serde_json::Value::Object(options_map);

                        while element_finder_regex().is_match(content.as_str()) && rounds < 5 {
                            content = match content_transform::transform_content(
                                content,
                                Some(data.clone()),
                                None,
                                Some(ProductOSContentOptions::new(options.clone())),
                            ) {
                                Ok(c) => c,
                                Err(error) => return Err(transform_failure(error)),
                            };
                            rounds += 1;
                        }

                        content = match content_transform::transform_content(
                            content,
                            Some(data.clone()),
                            Some(path_variables),
                            None,
                        ) {
                            Ok(c) => c,
                            Err(error) => return Err(transform_failure(error)),
                        };

                        let content_type = match asset.content_type.to_owned() {
                            None => template.content_type,
                            Some(ct) => ct,
                        };

                        Ok((content, content_type))
                    }
                    Err(e) => Err(e),
                }
            }
        }
    }

    /// Generates an error response page
    ///
    /// Attempts to find and render a custom error page for the given domain and status code.
    /// Falls back to an empty response if no custom error page is configured.
    ///
    /// # Arguments
    ///
    /// * `domain` - The domain to find the error page for
    /// * `status_code` - The HTTP status code (e.g., 404, 500)
    ///
    /// # Returns
    ///
    /// An HTTP response with the error content or an empty body
    pub async fn error_response(&self, domain: String, status_code: StatusCode) -> Response {
        let started = std::time::Instant::now();
        let numeric_error_code = status_code.as_u16();
        let result = self
            .content_store
            .get_one::<ProductOSContentAsset>(&ProductOSContentAsset::relational_query_advanced(
                product_os_store::Fields::AllInTables(vec!["ProductOSContentAssets".to_string()]),
                Some(product_os_store::Join::InnerJoin(
                    product_os_store::Table::Table("ProductOSContentSites".to_string()),
                    "ProductOSContentAssets.site".to_string(),
                    "ProductOSContentSites.identifier".to_string(),
                )),
                Some(product_os_store::Expression::And3(
                    Box::new(product_os_store::Expression::EqualTo(
                        "ProductOSContentAssets.content_kind->>'type'".to_string(),
                        "Error".to_string(),
                    )),
                    Box::new(product_os_store::Expression::EqualTo(
                        "(ProductOSContentAssets.content_kind->>'value')::numeric".to_string(),
                        numeric_error_code.to_string(),
                    )),
                    Box::new(product_os_store::Expression::EqualTo(
                        "ProductOSContentSites.domain".to_string(),
                        domain.to_string(),
                    )),
                )),
                None,
                None,
                None,
            ))
            .await;
        self.error_response_from_lookup(result, status_code, started)
            .await
    }

    async fn error_response_from_lookup(
        &self,
        result: Result<Option<ProductOSContentAsset>, product_os_store::ProductOSStoreError>,
        status_code: StatusCode,
        started: std::time::Instant,
    ) -> Response {
        let (stage, error) = match result {
            Ok(Some(asset)) => match self.construct_content_with_template(asset, vec![]).await {
                Ok((content, _)) => match ResponseBuilder::default()
                    .status(status_code)
                    .body(Body::from(content))
                {
                    Ok(response) => return response,
                    Err(_) => (
                        "response_build",
                        Some(ProductOSContentError::Failure(
                            ContentFailureKind::ResponseBuild,
                        )),
                    ),
                },
                Err(error) => ("render", Some(error)),
            },
            Ok(None) => ("lookup", None),
            Err(error) => ("lookup", Some(ProductOSContentError::StorageFailure(error))),
        };
        let response = ResponseBuilder::default()
            .status(status_code)
            .body(Body::empty())
            .expect("fixed empty response");
        events::emit_error_page_fallback(
            &self.log_trace,
            stage,
            error.as_ref(),
            status_code.as_u16(),
            started.elapsed().as_millis().min(u64::MAX as u128) as u64,
        );
        response
    }
}

#[cfg(feature = "platform")]
#[async_trait]
impl Feature for ProductOSContentPlatform {
    fn identifier(&self) -> String {
        "Content".to_string()
    }

    async fn register(
        &self,
        feature: Arc<dyn Feature>,
        base_path: String,
        router: &mut ProductOSRouter,
    ) -> RegistryFeature {
        let path = match base_path.as_str() {
            "" => None,
            _ => Some(base_path.clone()),
        };

        let platform = Arc::new(ProductOSContentPlatform {
            content_store: self.content_store.clone(),
            cache_store: self.cache_store.clone(),
            controller: self.controller.clone(),
            tag_generator: self.tag_generator.clone(),
            auth_base_path: self.auth_base_path.clone(),
            log_trace: self.log_trace.clone(),
        });

        content_handler::content_handler(path, router, platform);

        let path_string = match base_path.as_str() {
            "" => "/*fallback_path".to_string(),
            _ => base_path.clone(),
        };

        RegistryFeature {
            identifier: "Content".to_string(),
            paths: vec![path_string],
            feature: Some(feature),
            feature_mut: None,
        }
    }

    async fn register_mut(
        &self,
        _feature: Arc<Mutex<dyn Feature>>,
        _base_path: String,
        _router: &mut ProductOSRouter,
    ) -> RegistryFeature {
        RegistryFeature {
            identifier: "Content".to_string(),
            paths: vec![],
            feature: None,
            feature_mut: None,
        }
    }

    async fn request(
        &self,
        _action: &product_os_capabilities::What,
        _input: &Option<serde_json::Value>,
        _semver: &str,
    ) -> Response {
        ResponseBuilder::default()
            .status(StatusCode::NOT_IMPLEMENTED)
            .body(Body::from("{}"))
            .expect("Failed to build NOT_IMPLEMENTED response")
            .into_response()
    }

    async fn request_mut(
        &mut self,
        action: &product_os_capabilities::What,
        input: &Option<serde_json::Value>,
        semver: &str,
    ) -> Response {
        self.request(action, input, semver).await
    }
}

#[cfg(all(test, feature = "platform"))]
mod diagnostic_cause_tests {
    use super::*;
    use product_os_router::shared::RequestBuilder;
    #[test]
    fn diagnostic_auth_payload_encodes_values_without_json_interpolation() {
        let token = "PRIVATE_TOKEN\"\\\n";
        let scopes = "PRIVATE_SCOPE\"\n";
        let payload = authentication_payload(token, scopes);
        assert_eq!(payload["token"], token);
        assert_eq!(payload["scope"], scopes);
        assert_eq!(payload.as_object().unwrap().len(), 2);
        let roundtrip: Value = serde_json::from_str(&payload.to_string()).unwrap();
        assert_eq!(roundtrip, payload);
    }
    #[test]
    fn diagnostic_transform_causes_and_auth_infrastructure_are_distinct() {
        let (_, trace, capture) = events::tests::fixture();
        for (error, reason) in [
            (TransformError::ValueInvalid, "transform_value_invalid"),
            (TransformError::FormatInvalid, "transform_format_invalid"),
            (
                TransformError::ExpressionError,
                "transform_expression_failed",
            ),
        ] {
            let ProductOSContentError::Failure(kind) = transform_failure(error) else {
                panic!("typed transform cause missing")
            };
            assert_eq!(kind.diagnostic_detail().1, reason);
            events::emit_known_failure(&trace, "render", kind);
        }
        for kind in [
            ContentFailureKind::TokenMissing,
            ContentFailureKind::TokenEncoding,
            ContentFailureKind::ControllerMissing,
            ContentFailureKind::ControllerBusy,
            ContentFailureKind::AuthenticationDispatch,
            ContentFailureKind::AuthenticationResponse,
            ContentFailureKind::ResponseBuild,
            ContentFailureKind::TemplateBinary,
            ContentFailureKind::TemplateLayout,
            ContentFailureKind::ElementBinary,
            ContentFailureKind::ElementShape,
            ContentFailureKind::ElementPattern,
        ] {
            events::emit_known_failure(&trace, "content_request", kind);
        }
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 15);
        assert!(records[..3]
            .iter()
            .all(|(code, _)| code == events::OPERATION_FAILED.code.as_str()));
        assert!(records[3..5]
            .iter()
            .all(|(code, _)| code == events::REQUEST_REJECTED.code.as_str()));
        assert!(records[5..]
            .iter()
            .all(|(code, _)| code == events::OPERATION_FAILED.code.as_str()));
        assert!(!format!("{records:?}").contains("PRIVATE_"));
        assert!(ContentFailureKind::ControllerMissing.legacy_unauthorized());
        assert!(!ContentFailureKind::ControllerBusy.legacy_unauthorized());
    }
    #[tokio::test]
    async fn diagnostic_direct_generation_retains_host_cause_without_path() {
        let (store, trace, _) = events::tests::fixture();
        let platform =
            ProductOSContentPlatform::new(store, None, None, "/auth".into()).with_log_trace(trace);
        let request = RequestBuilder::default()
            .uri("/PRIVATE_PATH")
            .body(Body::empty())
            .unwrap();
        let error = platform.generate_content(request).await.err().unwrap();
        assert!(matches!(
            error,
            ProductOSContentError::Failure(ContentFailureKind::HostMissing)
        ));
        assert!(!error.to_string().contains("PRIVATE_"));
    }
    #[tokio::test]
    async fn diagnostic_error_page_fallback_preserves_stage_cause_and_status() {
        let (store, trace, capture) = events::tests::fixture();
        let platform =
            ProductOSContentPlatform::new(store, None, None, "/auth".into()).with_log_trace(trace);
        let reason = product_os_store::ProductOSStoreError::ConnectionError(String::new())
            .diagnostic_detail()
            .0;
        let failed = platform
            .error_response_from_lookup(
                Err(product_os_store::ProductOSStoreError::ConnectionError(
                    "PRIVATE_BACKEND_CAUSE".into(),
                )),
                StatusCode::UNAUTHORIZED,
                std::time::Instant::now(),
            )
            .await;
        assert_eq!(failed.status(), StatusCode::UNAUTHORIZED);
        let mut asset = ProductOSContentAsset::default();
        asset.reference = "PRIVATE_REFERENCE".into();
        asset.template = None;
        let render_failed = platform
            .error_response_from_lookup(
                Ok(Some(asset)),
                StatusCode::NOT_FOUND,
                std::time::Instant::now(),
            )
            .await;
        assert_eq!(render_failed.status(), StatusCode::NOT_FOUND);
        let default = platform
            .error_response("PRIVATE_DOMAIN".into(), StatusCode::INTERNAL_SERVER_ERROR)
            .await;
        assert_eq!(default.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let records = capture.0.lock().unwrap();
        assert_eq!(records.len(), 3);
        for (index, expected_stage, expected_reason, status) in [
            (0, "lookup", reason, "401"),
            (1, "render", "template_missing", "404"),
            (2, "lookup", "not_configured", "500"),
        ] {
            assert!(records[index]
                .1
                .iter()
                .any(|(k, v)| k == "stage" && v == expected_stage));
            assert!(records[index]
                .1
                .iter()
                .any(|(k, v)| k == "reason" && v == expected_reason));
            assert!(records[index]
                .1
                .iter()
                .any(|(k, v)| k == "status" && v == status));
            assert!(records[index]
                .1
                .iter()
                .any(|(k, v)| k == "outcome" && v == "empty_response_ready"));
        }
        assert_eq!(records[0].0, events::ERROR_PAGE_DEGRADED.code.as_str());
        assert_eq!(records[1].0, events::ERROR_PAGE_DEGRADED.code.as_str());
        assert_eq!(records[2].0, events::ERROR_PAGE_DEFAULT.code.as_str());
        assert!(!format!("{records:?}").contains("PRIVATE_"));
    }
}
