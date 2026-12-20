//! Product OS MCP server/client framework.
//!
//! Provides module composition, capability registries, protocol routing over
//! [`product_os_jsonrpc`], Cursor-compatible response shaping, and Product OS
//! baseline tools/resources/prompts.

#![warn(missing_docs)]

pub mod args;
pub mod build_info;
pub mod config;
pub mod error;
/// Consumer-configured MCP operation event points.
pub mod events;
/// OAuth Protected Resource Metadata and challenge helpers for remote MCP servers.
pub mod oauth_metadata;
pub mod protocol;

#[cfg(feature = "server")]
pub mod composition;
#[cfg(feature = "server")]
pub mod registry;
#[cfg(feature = "server")]
pub mod response;

#[cfg(feature = "server")]
pub mod baseline;

#[cfg(feature = "server")]
pub mod compat;

#[cfg(feature = "server")]
pub mod extensions;

#[cfg(feature = "server")]
pub mod extensibility;

#[cfg(feature = "server")]
pub mod governance;

#[cfg(feature = "server")]
pub use governance::GovernedMcpRuntime;

#[cfg(feature = "server")]
pub mod runtime_extensions;

#[cfg(feature = "server")]
pub mod server;

#[cfg(feature = "client")]
pub mod client;

#[cfg(feature = "client-http")]
pub mod streamable_http;

#[cfg(feature = "http")]
pub mod http;

pub use build_info::BuildInfo;
pub use config::{ClientProfile, ProductOSMcpConfig};
pub use error::{ProductOSMcpError, Result};

#[cfg(feature = "server")]
pub use composition::{
    BuiltMcpServer, McpManifest, McpModule, McpOverlay, McpRuntimeContext,
    ProductOSMcpServerBuilder,
};
#[cfg(feature = "server")]
pub use registry::{
    CompletionHandler, McpAuthenticatedContext, McpAuthenticatedPrincipal, McpRegistry,
    McpRequestContext, PromptHandler, RegisteredPrompt, RegisteredResource, RegisteredTool,
    ResourceHandler, ToolHandler,
};
#[cfg(feature = "server")]
pub use response::McpResponseBuilder;

#[cfg(feature = "server")]
pub use runtime_extensions::{
    ExtensionManifest, McpBaseServerConfig, RuntimeExtensionsModule, RuntimeExtensionsSettings,
    SCHEMA_V1,
};

#[cfg(feature = "server")]
pub use server::ProductOSMcpServer;

#[cfg(feature = "persist-store")]
pub use extensibility::PersistStore;

#[cfg(feature = "client")]
pub use client::{merge_tool_name, McpClient, McpClientSession};
#[cfg(feature = "client")]
pub use product_os_jsonrpc::JsonRpcTerminationHandle;

#[cfg(feature = "client-http")]
pub use streamable_http::{McpStreamableHttpClientSession, McpStreamableHttpTerminationHandle};
