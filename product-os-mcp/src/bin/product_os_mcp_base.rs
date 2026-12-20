//! Configurable MCP base server with runtime manifest extensions.

use std::path::PathBuf;
use std::process;

use product_os_mcp::{BuildInfo, McpBaseServerConfig, ProductOSMcpServer};

fn usage() -> ! {
    eprintln!(
        "Usage: product-os-mcp-base --config <path>\n\
         \n\
         Loads a JSON server config with optional runtime extension manifests.\n\
         See docs/extensions.md for the manifest schema."
    );
    process::exit(2);
}

fn parse_args() -> PathBuf {
    let mut args = std::env::args().skip(1);
    let mut config_path: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--config" => {
                config_path = Some(PathBuf::from(args.next().unwrap_or_else(|| usage())));
            }
            "--help" | "-h" => usage(),
            other => {
                eprintln!("unknown argument: {other}");
                usage();
            }
        }
    }
    config_path.unwrap_or_else(|| usage())
}

fn main() {
    let config_path = parse_args();
    let (config, _base) = match McpBaseServerConfig::load_from_file(&config_path) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("product-os-mcp-base: config error: {e}");
            process::exit(1);
        }
    };

    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    if let Err(e) = rt.block_on(run(config)) {
        eprintln!("product-os-mcp-base: {e}");
        process::exit(1);
    }
}

async fn run(config: McpBaseServerConfig) -> product_os_mcp::Result<()> {
    let mut builder = ProductOSMcpServer::builder(config.mcp.name.clone())
        .client_profile(config.mcp.client_profile);

    if let Some(instructions) = &config.mcp.instructions {
        builder = builder.instructions(instructions.clone());
    }
    if !config.mcp.disabled_tools.is_empty() {
        builder = builder.overlay(product_os_mcp::McpOverlay::from_config(&config.mcp));
    }
    if config.extensions.manifests.is_empty() && config.extensions.dirs.is_empty() {
        // no extensions configured
    } else {
        builder = builder.runtime_extensions(config.extensions);
    }

    let built = builder.build().await?;
    let mut server = ProductOSMcpServer::from_built(built);
    if let Some(version) = config.mcp.version.as_ref().filter(|v| !v.trim().is_empty()) {
        let mut build = BuildInfo::from_env();
        build.version = version.clone();
        server = server.with_build_info(build);
    }
    server.serve_stdio().await
}
