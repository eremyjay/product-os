//! Live CA trust test: start proxy with managed CA and run active HTTPS probe.
//!
//! ```bash
//! cargo run --example ca_trust_live_test --features="default,cli"
//! ```

use product_os_proxy::{
    active_https_self_test, run_post_startup_active_probe, wait_for_proxy_ready, NetworkProxy,
    NetworkProxyCertificateAuthority, NetworkProxyCertificateAuthorityManaged,
    NetworkProxyCertificateAuthorityTrust, NetworkProxyCompression, NetworkProxyNetwork, Proxy,
};
use product_os_security::certificates::{ManagedCa, ManagedCaConfig};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::INFO)
        .try_init()
        .ok();

    let storage_dir = std::env::temp_dir().join("product-os-ca-live-test");
    std::fs::create_dir_all(&storage_dir)?;

    let managed =
        ManagedCa::load_or_create(&ManagedCaConfig::with_storage_dir(storage_dir.clone()))?;
    println!("CA: {}", managed.cert_path().display());
    println!("fingerprint: {}", managed.fingerprint_sha256()?);

    let port = 18888_u16;
    let config = NetworkProxy {
        enable: true,
        network: NetworkProxyNetwork {
            secure: true,
            host: "127.0.0.1".to_string(),
            port,
            listen_all_interfaces: false,
            allow_insecure: false,
            insecure_port: port + 1,
        },
        certificate_authority: Some(NetworkProxyCertificateAuthority {
            managed: Some(NetworkProxyCertificateAuthorityManaged {
                enabled: true,
                storage_path: Some(storage_dir.to_string_lossy().into()),
                serve_cert_endpoint: true,
                ..Default::default()
            }),
            trust: Some(NetworkProxyCertificateAuthorityTrust {
                verify_on_startup: false,
                active_https_probe: true,
                targets: vec!["macos-user".to_string()],
                ..Default::default()
            }),
            ..Default::default()
        }),
        compression: NetworkProxyCompression::None,
        custom_requester: false,
        enable_tunnel: false,
        ..Default::default()
    };

    let mut proxy = Proxy::new(config);
    proxy.run().await.map_err(|e| format!("{e}"))?;

    wait_for_proxy_ready("127.0.0.1", port).await?;
    println!("proxy listening on 127.0.0.1:{port}");

    let trust = NetworkProxyCertificateAuthorityTrust {
        active_https_probe: true,
        targets: vec!["macos-user".to_string()],
        ..Default::default()
    };

    println!("running active HTTPS self-test (requires macos-user trust)...");
    match active_https_self_test(&managed, "127.0.0.1", port).await {
        Ok(()) => println!("active HTTPS self-test: PASSED"),
        Err(e) => println!("active HTTPS self-test: FAILED ({e})"),
    }

    run_post_startup_active_probe(&managed, &trust, "127.0.0.1", port)
        .await
        .map_err(|e| format!("{e}"))?;

    proxy.halt().await.map_err(|e| format!("{e}"))?;
    Ok(())
}
