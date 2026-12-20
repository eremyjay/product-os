//! Runtime extension loading from manifest files.

mod config;
mod handlers;
mod loader;
mod mounts;

pub use config::{
    ExtensionManifest, ManifestDirectoryMount, ManifestPrompt, ManifestResource, ManifestTool,
    McpBaseServerConfig, RuntimeExtensionsSettings, ToolHandlerSpec, SCHEMA_V1,
};
pub use loader::{
    load_manifest, load_manifest_with_log_trace, register_manifest,
    register_manifest_with_log_trace, RuntimeExtensionsModule,
};
pub use mounts::{guess_mime, resolve_mount_path};
