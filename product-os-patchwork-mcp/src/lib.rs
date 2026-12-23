//! Local MCP server for Patchwork. The adapter communicates with the native
//! CLI through its versioned JSON API.

mod api;
pub mod config;
mod coordinator;
mod git_guide;
mod server;

pub use api::PatchworkApi;

use rmcp::{transport::stdio, ServiceExt};

/// Serve MCP over standard input and output until the client disconnects.
pub async fn serve_stdio() -> Result<(), Box<dyn std::error::Error>> {
    let config = config::Config::from_environment().map_err(std::io::Error::other)?;
    let api = api::PatchworkApi::new(config);
    serve_with_api(api).await
}

/// Serve MCP with a host-owned tool observation hook.
#[cfg(feature = "observability")]
pub async fn serve_stdio_with_log_trace(
    trace: product_os_log_trace::LogTrace,
) -> Result<(), Box<dyn std::error::Error>> {
    let config = config::Config::from_environment().map_err(std::io::Error::other)?;
    serve_with_api(api::PatchworkApi::new(config).with_log_trace(trace)).await
}

async fn serve_with_api(api: api::PatchworkApi) -> Result<(), Box<dyn std::error::Error>> {
    let server = server::PatchworkServer::connect(api)
        .await
        .map_err(std::io::Error::other)?;
    let service = server.serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
#[cfg(feature = "observability")]
mod observability;
