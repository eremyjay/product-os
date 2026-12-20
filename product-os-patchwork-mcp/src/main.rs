use tracing_subscriber::EnvFilter;

fn main() {
    // The same executable can serve as the versioned API worker when
    // explicitly selected with --patchwork-bin. Native workers re-enter it.
    let api = std::env::args_os().nth(1).is_some_and(|arg| arg == "api");
    if api
        || std::env::var_os("PATCHWORK_API_CHILD").is_some()
        || std::env::var_os("PATCHWORK_STITCH_CHECK_WORKER").is_some()
        || std::env::var_os("PATCHWORK_WEAVE_WORKFLOW_WORKER").is_some()
    {
        product_os_patchwork::run_cli();
        return;
    }
    serve();
}

#[tokio::main]
async fn serve() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();

    if let Err(error) = product_os_patchwork_mcp::serve_stdio().await {
        eprintln!("patchwork-mcp: {error}");
        std::process::exit(2);
    }
}
