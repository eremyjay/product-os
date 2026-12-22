//! Bound repeated listener failures so a failing socket cannot flood logs.
extern crate std as real_std;
#[allow(unused_imports)]
use self::real_std::{
    borrow::ToOwned,
    boxed::Box,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use core::time::Duration;
use product_os_log_trace::LogTrace;

const INITIAL_DELAY: Duration = Duration::from_millis(10);
const MAX_DELAY: Duration = Duration::from_secs(1);

fn next_delay(delay: Duration) -> Duration {
    delay.saturating_mul(2).min(MAX_DELAY)
}

/// Accept a connection, reporting failures and delaying repeated retries.
/// A successful accept resets the delay for the next call. Dropping the
/// future also cancels a pending retry delay.
pub async fn accept_with_backoff(
    listener: &tokio::net::TcpListener,
    trace: &LogTrace,
    transport: &'static str,
) -> (tokio::net::TcpStream, real_std::net::SocketAddr) {
    let mut delay = INITIAL_DELAY;
    loop {
        match listener.accept().await {
            Ok(connection) => return connection,
            Err(error) => {
                crate::server_core::events::emit_connection_io_failed(
                    trace, transport, "accept", &error,
                );
                tokio::time::sleep(delay).await;
                delay = next_delay(delay);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retry_delay_grows_and_is_capped() {
        let mut delay = INITIAL_DELAY;
        assert_eq!(next_delay(delay), Duration::from_millis(20));
        for _ in 0..20 {
            delay = next_delay(delay);
            assert!(delay <= MAX_DELAY);
        }
        assert_eq!(delay, MAX_DELAY);
        assert_eq!(next_delay(delay), MAX_DELAY);
    }
}
