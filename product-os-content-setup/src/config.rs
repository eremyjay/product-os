//! Content server configuration.

use core::default::Default;
use serde::{Deserialize, Serialize};

use product_os_configuration::{ConfigError, ProductOSConfig};

/// Content server configuration
#[derive(Clone, Debug, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Content {
    /// Content setup configuration
    pub setup: ContentSetup,
}

/// Content setup configuration for static file serving
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
#[allow(clippy::struct_excessive_bools)]
pub struct ContentSetup {
    /// Base path for content files
    pub base_path: String,
    /// Serve template files
    pub add_templates: bool,
    /// Serve JavaScript files
    pub add_javascript: bool,
    /// Serve CSS/stylesheet files
    pub add_stylesheet: bool,
    /// Serve font files
    pub add_fonts: bool,
    /// Serve image files
    pub add_images: bool,
    /// Serve general files
    pub add_files: bool,
    /// Serve custom error pages
    pub add_error: bool,
    /// Serve view templates
    pub add_views: bool,
    /// Serve applet files
    pub add_applets: bool,
    /// Enable CMS functionality
    pub add_cms: bool,
}

impl Default for ContentSetup {
    fn default() -> Self {
        Self::new()
    }
}

impl ContentSetup {
    /// Creates a new `ContentSetup` with all features disabled
    #[must_use]
    pub fn new() -> Self {
        Self {
            base_path: String::new(),
            add_templates: false,
            add_javascript: false,
            add_stylesheet: false,
            add_fonts: false,
            add_images: false,
            add_files: false,
            add_error: false,
            add_views: false,
            add_applets: false,
            add_cms: false,
        }
    }
}

impl ProductOSConfig for Content {
    const SECTION_KEY: &'static str = "content";

    fn validate(&self) -> Result<(), ConfigError> {
        Ok(())
    }
}
