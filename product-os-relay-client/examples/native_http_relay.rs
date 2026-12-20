//! Native HTTP relay demonstration for a trusted Product OS Relay gateway.
//!
//! This is intentionally a development host: its in-memory enrollment storage and fixed-token
//! validator are not suitable for a deployed participant.  A production host must use OS-backed
//! [`SecureStorage`] and signature validation bound to the enrolled client and exact target.
//!
//! The example is useful with a development gateway that issues the configured fixed relay token
//! for the configured target.  Unlike the browser client, the native executor is not governed by
//! page CORS and can return the target body through the relay.

use product_os_relay::{RelayError, RelayErrorCode};
use product_os_relay_client::{
    serve_wss_session, NativeRelayClient, NativeTransportExecutor, RelayTokenValidator,
    SecureStorage,
};
use std::sync::Mutex;
use std::time::Duration;

struct MemoryStore(Mutex<Option<String>>);

impl SecureStorage for MemoryStore {
    fn load_enrollment_bearer(&self) -> Result<Option<String>, RelayError> {
        Ok(self.0.lock().expect("memory store lock").clone())
    }

    fn save_enrollment_bearer(&self, bearer: &str) -> Result<(), RelayError> {
        *self.0.lock().expect("memory store lock") = Some(bearer.into());
        Ok(())
    }

    fn clear_enrollment_bearer(&self) -> Result<(), RelayError> {
        *self.0.lock().expect("memory store lock") = None;
        Ok(())
    }
}

struct FixedDemoTokenValidator {
    token: String,
    target: String,
}

impl RelayTokenValidator for FixedDemoTokenValidator {
    fn validate(&self, token: &str, method: &str, target: &str) -> Result<(), RelayError> {
        if token == self.token && method == "GET" && target == self.target {
            return Ok(());
        }
        Err(RelayError::new(
            RelayErrorCode::InvalidToken,
            "development relay token does not match the approved GET target",
        ))
    }
}

fn required_environment(name: &str) -> Result<String, Box<dyn std::error::Error>> {
    std::env::var(name).map_err(|_| format!("set {name} before running this example").into())
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let gateway_url = required_environment("RELAY_GATEWAY_URL")?;
    let enrollment_bearer = required_environment("RELAY_ENROLLMENT_BEARER")?;
    let target = required_environment("RELAY_DEMO_TARGET_URL")?;
    let relay_token = required_environment("RELAY_DEMO_RELAY_TOKEN")?;

    if !gateway_url.starts_with("wss://") {
        return Err(
            "RELAY_GATEWAY_URL must use wss:// with a certificate trusted by this host".into(),
        );
    }
    if !(target.starts_with("https://") || target.starts_with("http://")) {
        return Err("RELAY_DEMO_TARGET_URL must be an absolute http(s) URL".into());
    }

    let mut client = NativeRelayClient::restore(MemoryStore(Mutex::new(None)))?;
    client.enroll(&enrollment_bearer)?;
    println!("native relay enrolling with a short-lived WSS gateway session");
    println!("approved outbound target: {target}");

    serve_wss_session(
        &mut client,
        &gateway_url,
        &FixedDemoTokenValidator {
            token: relay_token,
            target,
        },
        &NativeTransportExecutor::new(Duration::from_secs(30), 1_048_576),
    )
    .await?;
    Ok(())
}
