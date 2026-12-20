//! API Stability Tests
//!
//! These tests ensure that the public API remains stable and backward compatible.
//! They test basic construction, serialization, and core functionality without
//! requiring full integration.

use product_os_connector::ConnectorKind;

#[cfg(feature = "definition")]
use product_os_connector::Definition;

#[cfg(feature = "connectors")]
#[test]
fn test_connector_kind_serialization() {
    let rest = ConnectorKind::Rest;
    let json = serde_json::to_string(&rest).expect("Failed to serialize");
    assert_eq!(json, r#""rest""#);

    let graphql = ConnectorKind::GraphQL;
    let json = serde_json::to_string(&graphql).expect("Failed to serialize");
    assert_eq!(json, r#""graphql""#);

    let websocket = ConnectorKind::WebSocket;
    let json = serde_json::to_string(&websocket).expect("Failed to serialize");
    assert_eq!(json, r#""websocket""#);
}

#[cfg(feature = "connectors")]
#[test]
fn test_connector_kind_deserialization() {
    let rest: ConnectorKind = serde_json::from_str(r#""rest""#).expect("Failed to deserialize");
    matches!(rest, ConnectorKind::Rest);

    let graphql: ConnectorKind = serde_json::from_str(r#""graphql""#).expect("Failed to deserialize");
    matches!(graphql, ConnectorKind::GraphQL);

    let websocket: ConnectorKind = serde_json::from_str(r#""websocket""#).expect("Failed to deserialize");
    matches!(websocket, ConnectorKind::WebSocket);
}

#[cfg(feature = "connectors")]
#[test]
fn test_connector_kind_clone() {
    let kind = ConnectorKind::Rest;
    let cloned = kind.clone();

    let json1 = serde_json::to_string(&kind).unwrap();
    let json2 = serde_json::to_string(&cloned).unwrap();
    assert_eq!(json1, json2);
}

#[test]
fn test_connector_kind_debug() {
    let kind = ConnectorKind::Rest;
    let debug_str = format!("{:?}", kind);
    assert_eq!(debug_str, "Rest");
}

#[cfg(feature = "definition")]
#[test]
fn test_definition_exists() {
    let _check = std::marker::PhantomData::<Definition>;
}

#[cfg(all(feature = "connectors", feature = "definition"))]
#[test]
fn test_product_os_connectors_api() {
    use product_os_connector::ProductOSConnectors;
    use std::collections::BTreeMap;
    
    // Test that ProductOSConnectors::new is callable
    let definitions = BTreeMap::new();
    let _connectors = ProductOSConnectors::new(definitions);
    
    // This ensures the basic API surface is stable
}




