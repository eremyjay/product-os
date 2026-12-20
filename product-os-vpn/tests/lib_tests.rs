//! Integration tests for product-os-vpn public API
//!
//! These tests ensure the external API remains stable and functional.

#[allow(deprecated)]
use product_os_vpn::{ProductOSVPN, Status, VPNConfig};
use product_os_vpn::{VPNProvider, NetworkProtocol as ConfigNetworkProtocol};

#[tokio::test]
async fn test_vpn_config_creation() {
    let temp_dir = std::env::temp_dir();
    let config_path = temp_dir.join("vpn_test_config");
    let creds_path = temp_dir.join("vpn_test_creds");

    std::fs::create_dir_all(&config_path).ok();
    std::fs::write(&creds_path, "test_user\ntest_pass").ok();

    #[allow(deprecated)]
    let config = VPNConfig {
        base_relative: false,
        config_path: config_path.to_string_lossy().to_string(),
        credentials_path: creds_path.to_string_lossy().to_string(),
        protocol: product_os_vpn::VPNProtocol::OpenVPN,
        provider: VPNProvider::NordVPN,
        bind_host: Some("127.0.0.1".to_string()),
        identifier: "test_user".to_string(),
        key: "test_key".to_string(),
        config_server_archive: Some("https://example.com/archive.zip".to_string()),
        config_server_page: Some("https://example.com/servers".to_string()),
        network_protocol: ConfigNetworkProtocol::TCP,
    };

    let vpn = ProductOSVPN::new(config);

    let status = vpn.get_status().await;
    assert_eq!(status, Status::DISCONNECTED);

    let _host = vpn.get_host().await;
    let _port = vpn.get_port().await;
    let _address = vpn.get_address().await;

    std::fs::remove_dir_all(&config_path).ok();
    std::fs::remove_file(&creds_path).ok();
}

#[tokio::test]
async fn test_vpn_clone() {
    let temp_dir = std::env::temp_dir();
    let config_path = temp_dir.join("vpn_test_clone_config");
    let creds_path = temp_dir.join("vpn_test_clone_creds");

    std::fs::create_dir_all(&config_path).ok();
    std::fs::write(&creds_path, "test_user\ntest_pass").ok();

    #[allow(deprecated)]
    let config = VPNConfig {
        base_relative: false,
        config_path: config_path.to_string_lossy().to_string(),
        credentials_path: creds_path.to_string_lossy().to_string(),
        protocol: product_os_vpn::VPNProtocol::OpenVPN,
        provider: VPNProvider::NordVPN,
        bind_host: None,
        identifier: "test_user".to_string(),
        key: "test_key".to_string(),
        config_server_archive: None,
        config_server_page: None,
        network_protocol: ConfigNetworkProtocol::UDP,
    };

    let vpn1 = ProductOSVPN::new(config);
    let vpn2 = vpn1.clone();

    assert_eq!(vpn1.get_status().await, vpn2.get_status().await);

    std::fs::remove_dir_all(&config_path).ok();
    std::fs::remove_file(&creds_path).ok();
}

#[test]
fn test_relative_path_handling() {
    #[allow(deprecated)]
    let config = VPNConfig {
        base_relative: false,
        config_path: "test_config".to_string(),
        credentials_path: "test_creds".to_string(),
        protocol: product_os_vpn::VPNProtocol::OpenVPN,
        provider: VPNProvider::NordVPN,
        bind_host: None,
        identifier: "test_user".to_string(),
        key: "test_key".to_string(),
        config_server_archive: None,
        config_server_page: None,
        network_protocol: ConfigNetworkProtocol::ANY,
    };

    let _vpn = ProductOSVPN::new(config);

    let current_dir = std::env::current_dir().unwrap();
    let config_path = current_dir.join("test_config/nordvpn");
    std::fs::remove_dir_all(&config_path).ok();
    // Also clean up parent
    std::fs::remove_dir_all(current_dir.join("test_config")).ok();
}

#[test]
fn test_absolute_path_handling() {
    let temp_dir = std::env::temp_dir();
    let config_path = temp_dir.join("vpn_abs_config");
    let creds_path = temp_dir.join("vpn_abs_creds");

    #[allow(deprecated)]
    let config = VPNConfig {
        base_relative: false,
        config_path: config_path.to_string_lossy().to_string(),
        credentials_path: creds_path.to_string_lossy().to_string(),
        protocol: product_os_vpn::VPNProtocol::OpenVPN,
        provider: VPNProvider::NordVPN,
        bind_host: None,
        identifier: "test_user".to_string(),
        key: "test_key".to_string(),
        config_server_archive: None,
        config_server_page: None,
        network_protocol: ConfigNetworkProtocol::TCP,
    };

    let _vpn = ProductOSVPN::new(config);

    assert!(config_path.exists(), "Base config path should be created");

    std::fs::remove_dir_all(&config_path).ok();
}

#[test]
fn test_status_enum_serialization() {
    let status = Status::DISCONNECTED;
    let json = serde_json::to_string(&status).expect("Should serialize");
    let deserialized: Status = serde_json::from_str(&json).expect("Should deserialize");
    assert_eq!(status, deserialized);

    let status2 = Status::CONNECTED;
    let json2 = serde_json::to_string(&status2).expect("Should serialize");
    let deserialized2: Status = serde_json::from_str(&json2).expect("Should deserialize");
    assert_eq!(status2, deserialized2);
}

#[tokio::test]
async fn test_network_protocol_any_randomization() {
    let temp_dir = std::env::temp_dir();
    let config_path = temp_dir.join("vpn_any_config");
    let creds_path = temp_dir.join("vpn_any_creds");

    std::fs::create_dir_all(&config_path).ok();
    std::fs::write(&creds_path, "test\ntest").ok();

    for _ in 0..5 {
        #[allow(deprecated)]
        let config = VPNConfig {
            base_relative: false,
            config_path: config_path.to_string_lossy().to_string(),
            credentials_path: creds_path.to_string_lossy().to_string(),
            protocol: product_os_vpn::VPNProtocol::OpenVPN,
            provider: VPNProvider::NordVPN,
            bind_host: None,
            identifier: "test_user".to_string(),
            key: "test_key".to_string(),
            config_server_archive: None,
            config_server_page: None,
            network_protocol: ConfigNetworkProtocol::ANY,
        };

        let _vpn = ProductOSVPN::new(config);
    }

    std::fs::remove_dir_all(&config_path).ok();
    std::fs::remove_file(&creds_path).ok();
}

#[tokio::test]
async fn test_update_configuration_api() {
    let temp_dir = std::env::temp_dir();
    let config_path = temp_dir.join("vpn_update_config");
    let creds_path = temp_dir.join("vpn_update_creds");

    std::fs::create_dir_all(&config_path).ok();
    std::fs::write(&creds_path, "test\ntest").ok();

    #[allow(deprecated)]
    let config = VPNConfig {
        base_relative: false,
        config_path: config_path.to_string_lossy().to_string(),
        credentials_path: creds_path.to_string_lossy().to_string(),
        protocol: product_os_vpn::VPNProtocol::OpenVPN,
        provider: VPNProvider::NordVPN,
        bind_host: None,
        identifier: "test_user".to_string(),
        key: "test_key".to_string(),
        config_server_archive: None,
        config_server_page: None,
        network_protocol: ConfigNetworkProtocol::TCP,
    };

    let mut vpn = ProductOSVPN::new(config);

    // When download=false and extract=false, it attempts to read files
    let result = vpn.update_configuration(false, false).await;
    let _ = result;

    std::fs::remove_dir_all(&config_path).ok();
    std::fs::remove_file(&creds_path).ok();
}
