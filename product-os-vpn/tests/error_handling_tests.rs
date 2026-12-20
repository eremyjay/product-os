//! Tests for error handling scenarios

#[allow(deprecated)]
use product_os_vpn::{ProductOSVPN, VPNConfig};
use product_os_vpn::{VPNProvider, NetworkProtocol};

#[test]
fn test_config_path_creation() {
    let temp_dir = std::env::temp_dir();
    let config_path = temp_dir.join("vpn_new_path_test");
    let creds_path = temp_dir.join("vpn_new_creds_test");

    std::fs::remove_dir_all(&config_path).ok();
    std::fs::remove_file(&creds_path).ok();

    std::fs::write(&creds_path, "test\ntest").ok();

    #[allow(deprecated)]
    let config = VPNConfig {
        base_relative: false,
        config_path: config_path.to_string_lossy().to_string(),
        credentials_path: creds_path.to_string_lossy().to_string(),
        protocol: product_os_vpn::VPNProtocol::OpenVPN,
        provider: VPNProvider::NordVPN,
        bind_host: None,
        identifier: "test".to_string(),
        key: "test".to_string(),
        config_server_archive: None,
        config_server_page: None,
        network_protocol: NetworkProtocol::TCP,
    };

    let _vpn = ProductOSVPN::new(config);

    assert!(config_path.exists(), "Config path should be created");

    std::fs::remove_dir_all(&config_path).ok();
    std::fs::remove_file(&creds_path).ok();
}

#[tokio::test]
async fn test_update_configuration_without_archive_url() {
    let temp_dir = std::env::temp_dir();
    let config_path = temp_dir.join("vpn_no_archive_config");
    let creds_path = temp_dir.join("vpn_no_archive_creds");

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
        identifier: "test".to_string(),
        key: "test".to_string(),
        config_server_archive: None,
        config_server_page: None,
        network_protocol: NetworkProtocol::TCP,
    };

    let mut vpn = ProductOSVPN::new(config);

    let result = vpn.update_configuration(true, false).await;
    assert!(result.is_err());

    std::fs::remove_dir_all(&config_path).ok();
    std::fs::remove_file(&creds_path).ok();
}

#[test]
fn test_trailing_slash_handling() {
    let temp_dir = std::env::temp_dir();

    for (suffix, _label) in &[("", "without"), ("/", "with")] {
        let config_path = temp_dir.join(format!("vpn_slash_test_{}", suffix.replace('/', "none")));
        let creds_path = temp_dir.join(format!("vpn_slash_creds_{}", suffix.replace('/', "none")));

        std::fs::create_dir_all(&config_path).ok();
        std::fs::write(&creds_path, "test\ntest").ok();

        let mut path_str = config_path.to_string_lossy().to_string();
        path_str.push_str(suffix);

        #[allow(deprecated)]
        let config = VPNConfig {
            base_relative: false,
            config_path: path_str,
            credentials_path: creds_path.to_string_lossy().to_string(),
            protocol: product_os_vpn::VPNProtocol::OpenVPN,
            provider: VPNProvider::NordVPN,
            bind_host: None,
            identifier: "test".to_string(),
            key: "test".to_string(),
            config_server_archive: None,
            config_server_page: None,
            network_protocol: NetworkProtocol::TCP,
        };

        let _vpn = ProductOSVPN::new(config);

        std::fs::remove_dir_all(&config_path).ok();
        std::fs::remove_file(&creds_path).ok();
    }
}
