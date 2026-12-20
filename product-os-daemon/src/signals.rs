//! Signal handling for graceful daemon shutdown.
//!
//! Provides [`wait_for_shutdown_signal`] which blocks until the process receives
//! SIGTERM or SIGINT (Ctrl-C). The daemon server uses this to initiate graceful
//! shutdown: stop accepting new connections, wait for running jobs to drain,
//! and clean up resources.

/// Wait for a shutdown signal (SIGTERM or SIGINT).
///
/// Awaits until one of the two signals is received. It is
/// intended to be used in a `tokio::select!` alongside the main accept loop.
///
/// # Example
///
/// ```rust,no_run
/// # async fn example() {
/// tokio::select! {
///     _ = product_os_daemon::signals::wait_for_shutdown_signal() => {
///         println!("Shutdown signal received, cleaning up...");
///     }
///     _ = async { /* accept loop */ } => {}
/// }
/// # }
/// ```
pub async fn wait_for_shutdown_signal() {
    let ctrl_c = async {
        match tokio::signal::ctrl_c().await {
            Ok(()) => {}
            Err(e) => {
                tracing::error!(
                    "Failed to install Ctrl+C handler: {}. Waiting indefinitely.",
                    e
                );
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(e) => {
                tracing::error!(
                    "Failed to install SIGTERM handler: {}. Waiting indefinitely.",
                    e
                );
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {
            tracing::info!("Received SIGINT (Ctrl-C), initiating graceful shutdown");
        }
        _ = terminate => {
            tracing::info!("Received SIGTERM, initiating graceful shutdown");
        }
    }
}
