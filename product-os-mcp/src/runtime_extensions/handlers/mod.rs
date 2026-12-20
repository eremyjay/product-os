//! External tool handler adapters.

mod http;
mod mcp_child;
mod process;

pub use http::HttpToolHandler;
pub use mcp_child::{register_mcp_child_tools_with_log_trace, McpChildState};
pub use process::ProcessToolHandler;
