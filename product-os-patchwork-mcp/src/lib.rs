//! Local MCP server for Patchwork. The adapter communicates with the native
//! CLI through its versioned JSON API.

mod api;
pub mod config;
mod coordinator;
mod git_guide;
mod server;

use rmcp::{transport::stdio, ServiceExt};

/// Serve MCP over standard input and output until the client disconnects.
pub async fn serve_stdio() -> Result<(), Box<dyn std::error::Error>> {
    let config = config::Config::from_environment().map_err(std::io::Error::other)?;
    let api = api::PatchworkApi::new(config);
    let server = server::PatchworkServer::connect(api)
        .await
        .map_err(std::io::Error::other)?;
    let service = server.serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
