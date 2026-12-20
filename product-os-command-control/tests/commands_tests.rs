// Unit tests for commands module

use product_os_command_control::commands::{Ask, Command};
use product_os_request::{Method, Uri};
use std::collections::BTreeMap;
use std::str::FromStr;

#[test]
fn test_command_struct_creation() {
    let requester = product_os_request::ProductOSRequestClient::new();
    let uri = Uri::from_str("https://localhost:8443").unwrap();
    let verify_key = vec![1, 2, 3, 4];

    let command = Command {
        requester,
        node_url: uri.clone(),
        verify_key: verify_key.clone(),
        module: "test".to_string(),
        instruction: "ping".to_string(),
        data: None,
    };

    assert_eq!(command.module, "test");
    assert_eq!(command.instruction, "ping");
    assert_eq!(command.verify_key, verify_key);
    assert!(command.data.is_none());
}

#[test]
fn test_command_with_data() {
    let requester = product_os_request::ProductOSRequestClient::new();
    let uri = Uri::from_str("https://localhost:8443").unwrap();
    let verify_key = vec![1, 2, 3, 4];
    let data = serde_json::json!({"key": "value"});

    let command = Command {
        requester,
        node_url: uri,
        verify_key,
        module: "test".to_string(),
        instruction: "execute".to_string(),
        data: Some(data.clone()),
    };

    assert!(command.data.is_some());
    assert_eq!(command.data.unwrap(), data);
}

#[test]
fn test_ask_struct_creation() {
    let requester = product_os_request::ProductOSRequestClient::new();
    let uri = Uri::from_str("https://localhost:8443").unwrap();
    let verify_key = vec![1, 2, 3, 4];
    let headers = BTreeMap::new();
    let params = BTreeMap::new();

    let ask = Ask {
        requester,
        node_url: uri.clone(),
        verify_key: verify_key.clone(),
        path: "/api/test".to_string(),
        data: None,
        headers,
        params,
        method: Method::GET,
    };

    assert_eq!(ask.path, "/api/test");
    assert_eq!(ask.verify_key, verify_key);
    assert!(ask.data.is_none());
}

#[test]
fn test_ask_with_headers_and_params() {
    let requester = product_os_request::ProductOSRequestClient::new();
    let uri = Uri::from_str("https://localhost:8443").unwrap();
    let verify_key = vec![1, 2, 3, 4];

    let mut headers = BTreeMap::new();
    headers.insert("Content-Type".to_string(), "application/json".to_string());

    let mut params = BTreeMap::new();
    params.insert("limit".to_string(), "10".to_string());

    let data = serde_json::json!({"test": true});

    let ask = Ask {
        requester,
        node_url: uri,
        verify_key,
        path: "/api/query".to_string(),
        data: Some(data.clone()),
        headers: headers.clone(),
        params: params.clone(),
        method: Method::POST,
    };

    assert_eq!(ask.headers.len(), 1);
    assert_eq!(ask.params.len(), 1);
    assert_eq!(ask.headers.get("Content-Type").unwrap(), "application/json");
    assert_eq!(ask.params.get("limit").unwrap(), "10");
}

#[test]
fn test_ask_different_methods() {
    let requester = product_os_request::ProductOSRequestClient::new();
    let uri = Uri::from_str("https://localhost:8443").unwrap();
    let verify_key = vec![1, 2, 3, 4];

    let methods = vec![
        Method::GET,
        Method::POST,
        Method::PUT,
        Method::DELETE,
        Method::PATCH,
    ];

    for method in methods {
        let ask = Ask {
            requester: requester.clone(),
            node_url: uri.clone(),
            verify_key: verify_key.clone(),
            path: "/test".to_string(),
            data: None,
            headers: BTreeMap::new(),
            params: BTreeMap::new(),
            method: method.clone(),
        };

        assert_eq!(ask.method, method);
    }
}

// ===== clean_path tests =====
// clean_path is pub(crate) so we test it indirectly via the commands module.
// We use a re-export trick: since it's pub(crate) we can't access it from integration tests directly.
// Instead, we test the behavior through the public `ask` function's path handling,
// or we add a test-only re-export. For now, we'll use a separate unit test module in the crate.

// The following tests validate the configuration, which exercises the validation logic.

use product_os_command_control::CommandControl;
use product_os_configuration::ProductOSConfig;

#[test]
fn test_config_default_validates() {
    let config = CommandControl::default();
    assert!(config.validate().is_ok());
}
#[test]
fn test_config_invalid_max_servers_zero() {
    let config = CommandControl {
        max_servers: 0,
        ..Default::default()
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_config_invalid_max_failures_zero() {
    let config = CommandControl {
        max_failures: 0,
        ..Default::default()
    };
    assert!(config.validate().is_err());
}

#[test]
fn test_config_invalid_url() {
    let config = CommandControl {
        url_address: "not a valid url \x00\x01".to_string(),
        ..Default::default()
    };
    assert!(config.validate().is_err());
}
#[test]
fn test_config_invalid_cron() {
    let config = CommandControl {
        pulse_check_cron: "not a cron".to_string(),
        ..Default::default()
    };
    assert!(config.validate().is_err());
}
#[test]
fn test_config_invalid_monitor_cron() {
    let config = CommandControl {
        monitor_cron: "invalid".to_string(),
        ..Default::default()
    };
    assert!(config.validate().is_err());
}
#[test]
fn test_config_multiple_errors() {
    let config = CommandControl {
        max_servers: 0,
        max_failures: 0,
        ..Default::default()
    };
    let result = config.validate();
    assert!(result.is_err());
    // The error message should contain both issues
    let err_msg = format!("{}", result.unwrap_err());
    assert!(err_msg.contains("max_servers"));
    assert!(err_msg.contains("max_failures"));
}
