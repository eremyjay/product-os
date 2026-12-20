//! Model HTTP gateway: OpenAI-style reverse proxy with request/response filtering.
//!
//! The listen side is implemented with [`product_os_server::ProductOSServer`] (HTTP server);
//! upstream calls use `product-os-request`.

mod filter;
mod serve;

pub use serve::{ServeCli, ServeOptions, merge_serve_options, run_gateway_check, run_serve};
