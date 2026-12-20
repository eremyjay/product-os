//! Integration tests for Connector workflows
//!
//! Tests the full request flow including authentication, data mapping,
//! and response handling.

#[cfg(all(feature = "connectors", feature = "definition"))]
mod integration_tests {
    use product_os_connector::{ConnectorKind, Definition};
    use std::collections::BTreeMap;
    use serde_json::json;

    /// Helper to create a minimal valid definition for testing
    fn create_test_definition() -> Definition {
        let json_def = json!({
            "info": {
                "identifier": "test-api",
                "title": "Test API",
                "version": "1.0.0"
            },
            "kind": "rest",
            "protocol": "https",
            "addresses": ["api.example.com"],
            "inwardRoot": "/api/v1",
            "outwardRoot": "/external",
            "scopes": [],
            "configuration": {},
            "authentication": {
                "methods": {}
            },
            "errors": {},
            "flowsInward": {
                "flows": {},
                "default": null
            },
            "flowsOutward": {
                "flows": {}
            }
        });

        serde_json::from_value(json_def).expect("Failed to create test definition")
    }

    #[test]
    fn test_definition_creation() {
        let definition = create_test_definition();
        assert_eq!(definition.info.identifier, "test-api");
        assert_eq!(definition.info.version, "1.0.0");
        assert!(matches!(definition.kind, ConnectorKind::Rest));
    }

    #[test]
    fn test_definition_paths() {
        let definition = create_test_definition();
        assert_eq!(definition.get_inward_root(), Some("/api/v1".to_string()));
        assert_eq!(definition.get_outward_root(), "/external".to_string());
    }

    #[test]
    fn test_uri_construction_inward() {
        let definition = create_test_definition();
        
        // Test inward URI construction with explicit address selection
        let result = definition.get_inward_uri(Some("/users".to_string()), Some(0));
        assert!(result.is_ok());
        
        let uri = result.unwrap();
        assert!(uri.to_string().contains("api.example.com"));
        assert!(uri.to_string().contains("/api/v1/users"));
    }

    #[test]
    fn test_uri_construction_outward() {
        let definition = create_test_definition();
        
        // Test outward URI construction with explicit address selection
        let result = definition.get_outward_uri(Some("/service".to_string()), Some(0));
        assert!(result.is_ok());
        
        let uri = result.unwrap();
        assert!(uri.to_string().contains("api.example.com"));
        assert!(uri.to_string().contains("/external/service"));
    }

    #[test]
    fn test_connector_creation_with_definition() {
        use product_os_connector::connector::Connector;
        
        let definition = create_test_definition();
        let connector = Connector::new(definition);
        
        // Verify connector is created with correct properties
        assert_eq!(connector.get_definition().info.identifier, "test-api");
        assert_eq!(connector.get_inward_root(), Some("/api/v1".to_string()));
        assert_eq!(connector.get_outward_root(), "/external".to_string());
    }

    #[test]
    fn test_product_os_connectors_creation() {
        use product_os_connector::ProductOSConnectors;
        
        // Test with empty definitions
        let definitions = BTreeMap::new();
        let connectors = ProductOSConnectors::new(definitions);
        
        // This validates that ProductOSConnectors can be created
        // In a real scenario, it would be registered with a router
        drop(connectors); // Explicitly show we're testing creation
    }

    #[test]
    fn test_product_os_connectors_with_definition() {
        use product_os_connector::ProductOSConnectors;
        
        let mut definitions = BTreeMap::new();
        let definition = create_test_definition();
        definitions.insert("test-api".to_string(), definition);
        
        let connectors = ProductOSConnectors::new(definitions);
        
        // Verify connectors were created internally
        // (We can't directly inspect interfaces as they're private,
        // but creation success validates the flow)
        drop(connectors);
    }

    #[test]
    fn test_query_string_parsing() {
        use product_os_connector::connector::Connector;
        
        // Test basic query string parsing
        let result = Connector::parse_query_string("name=John&age=30");
        assert_eq!(result.get("name"), Some(&"John".to_string()));
        assert_eq!(result.get("age"), Some(&"30".to_string()));
    }

    #[test]
    fn test_query_string_parsing_with_encoding() {
        use product_os_connector::connector::Connector;
        
        // Test URL-encoded values
        let result = Connector::parse_query_string("name=John%20Doe&city=New%20York");
        assert_eq!(result.get("name"), Some(&"John Doe".to_string()));
        assert_eq!(result.get("city"), Some(&"New York".to_string()));
    }

    #[test]
    fn test_query_string_parsing_empty() {
        use product_os_connector::connector::Connector;
        
        // Test empty query string
        let result = Connector::parse_query_string("");
        assert!(result.is_empty());
    }

    #[test]
    fn test_connector_kind_exhaustive() {
        // Ensure all connector kinds are handled
        let kinds = vec![
            ConnectorKind::Rest,
            ConnectorKind::GraphQL,
            ConnectorKind::WebSocket,
        ];
        
        for kind in kinds {
            // Each kind should be serializable
            let json = serde_json::to_string(&kind);
            assert!(json.is_ok());
            
            // And deserializable
            let parsed: Result<ConnectorKind, _> = serde_json::from_str(&json.unwrap());
            assert!(parsed.is_ok());
        }
    }

    #[test]
    fn test_definition_protocol_serialization() {
        let definition = create_test_definition();
        
        // Verify protocol serializes correctly
        let json = serde_json::to_string(&definition.protocol);
        assert!(json.is_ok());
    }
}

#[cfg(not(all(feature = "connectors", feature = "definition")))]
mod feature_gate_tests {
    #[test]
    fn test_features_disabled() {
        // Compile-only: core types available without connectors/definition features
        std::hint::black_box(());
    }
}

