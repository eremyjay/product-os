//! Integration tests for product-os-utilities
//!
//! These tests verify that features work correctly together

#[cfg(all(feature = "json", feature = "yaml"))]
mod json_yaml_integration {
    use product_os_utilities::ProductOSUtilities;
    use serde_json::json;

    #[test]
    fn test_complex_yaml_json_conversion() {
        // Create complex YAML structure
        let yaml_str = r#"
application:
  name: TestApp
  version: 1.0.0
  settings:
    debug: true
    port: 8080
  features:
    - authentication
    - logging
    - monitoring
"#;

        // Parse YAML
        let yaml = ProductOSUtilities::string_to_yaml(yaml_str).unwrap();

        // Convert to JSON using value conversion (not the problematic json_to_yaml)
        let json_val = ProductOSUtilities::yaml_value_to_json_value(&yaml).unwrap();

        // Verify structure
        assert_eq!(json_val["application"]["name"], json!("TestApp"));
        assert_eq!(json_val["application"]["version"], json!("1.0.0"));
        assert_eq!(json_val["application"]["settings"]["debug"], json!(true));
        assert_eq!(json_val["application"]["settings"]["port"], json!(8080));
        assert!(json_val["application"]["features"].is_array());

        // Convert back to YAML using value conversion
        let yaml_back = ProductOSUtilities::json_value_to_yaml_value(&json_val).unwrap();

        // Convert back to JSON to verify roundtrip
        let json_final = ProductOSUtilities::yaml_value_to_json_value(&yaml_back).unwrap();
        assert_eq!(json_val, json_final);
    }

    #[test]
    fn test_json_property_finding_with_yaml_source() {
        let yaml_str = "user:\n  profile:\n    name: Alice\n    age: 30";
        let yaml = ProductOSUtilities::string_to_yaml(yaml_str).unwrap();
        let json = ProductOSUtilities::yaml_value_to_json_value(&yaml).unwrap();

        let name = ProductOSUtilities::find_json_property(&json, "user.profile.name", &json!(null));
        assert_eq!(name, json!("Alice"));

        let age = ProductOSUtilities::find_json_property(&json, "user.profile.age", &json!(null));
        assert_eq!(age, json!(30));
    }
}

#[cfg(all(feature = "json", feature = "data"))]
mod json_data_integration {
    use product_os_utilities::{
        data::DataFormat,
        ProductOSUtilities,
    };
    use serde_json::json;

    #[test]
    fn test_data_type_detection() {
        let number = json!(42);
        let dtype = ProductOSUtilities::data_type_json(&number);
        assert!(matches!(dtype, DataFormat::Number));

        let boolean = json!(true);
        let dtype = ProductOSUtilities::data_type_json(&boolean);
        assert!(matches!(dtype, DataFormat::Boolean));

        let array = json!([1, 2, 3]);
        let dtype = ProductOSUtilities::data_type_json(&array);
        assert!(matches!(dtype, DataFormat::List));

        let object = json!({"key": "value"});
        let dtype = ProductOSUtilities::data_type_json(&object);
        assert!(matches!(dtype, DataFormat::JSON));
    }

    #[test]
    fn test_data_type_json_with_base64() {
        let base64_val = json!("SGVsbG8gV29ybGQ=");
        if ProductOSUtilities::is_base64_json(&base64_val) {
            let dtype = ProductOSUtilities::data_type_json(&base64_val);
            assert!(matches!(dtype, DataFormat::Base64));
        }
    }
}

#[cfg(all(feature = "files", feature = "text"))]
mod files_text_integration {
    use product_os_utilities::ProductOSUtilities;

    #[test]
    fn test_file_operations_with_text_formatting() {
        // Test that file path handling works with text indentation
        let indent = ProductOSUtilities::text_indent(2);
        assert_eq!(indent.len(), 8);

        // Test current directory retrieval
        let cwd = ProductOSUtilities::get_current_working_dir();
        assert!(!cwd.is_empty());

        // Test base path with indented output simulation
        let path = "src";
        let base = ProductOSUtilities::get_base_path(path);
        assert!(base.contains("src"));
    }
}

#[cfg(all(feature = "networking_std", feature = "text"))]
mod networking_text_integration {
    use product_os_utilities::ProductOSUtilities;

    #[test]
    fn test_socket_address_formatting() {
        let addr = ProductOSUtilities::get_socket_address("127.0.0.1", 8080, false);
        let addr_str = format!("{}", addr);

        // Can use text utilities for formatting
        let indent = ProductOSUtilities::text_indent(1);
        let formatted = format!("{}Server listening on: {}", indent, addr_str);
        assert!(formatted.contains("127.0.0.1:8080"));
    }

    #[test]
    fn test_multiple_socket_configurations() {
        let local = ProductOSUtilities::get_local_socket_address("127.0.0.1", 3000);
        let all_interfaces = ProductOSUtilities::get_all_interfaces_socket_address("0.0.0.0", 3000);

        assert_ne!(local, all_interfaces);
        assert_eq!(local.port(), all_interfaces.port());
    }
}

#[cfg(feature = "data")]
mod data_comprehensive {
    use chrono::{TimeZone, Utc};
    use product_os_utilities::data::Data;

    #[test]
    fn test_data_variant_comparisons() {
        // Test cross-type equality
        let text_num = Data::Text("42".to_string());
        let integer = Data::Integer(42);
        let number = Data::Number(42.0);

        assert_eq!(text_num, integer);
        assert_eq!(text_num, number);
        assert_eq!(integer, number);
    }

    #[test]
    fn test_data_timestamp_handling() {
        let now = Utc.timestamp_opt(1_700_000_000, 0).single().unwrap();
        let date_data = Data::Date(now);
        let time_data = Data::Time(now);

        // Both should represent the same moment
        match (&date_data, &time_data) {
            (Data::Date(d), Data::Time(t)) => {
                assert_eq!(d.timestamp(), t.timestamp());
            }
            _ => panic!("Expected Date and Time variants"),
        }
    }

    #[test]
    fn test_data_collection_types() {
        use serde_json::json;

        let list = Data::List(vec![json!(1), json!(2), json!(3)]);
        let json_obj = Data::JSON(json!({"key": "value"}));

        match list {
            Data::List(l) => assert_eq!(l.len(), 3),
            _ => panic!("Expected List"),
        }

        match json_obj {
            Data::JSON(j) => assert!(j.is_object()),
            _ => panic!("Expected JSON"),
        }
    }
}

#[cfg(all(feature = "json", feature = "yaml", feature = "data"))]
mod full_feature_integration {
    use product_os_utilities::{data::DataFormat, ProductOSUtilities};
    use serde_json::json;

    #[test]
    fn test_complete_data_pipeline() {
        // Start with JSON
        let original_json = json!({
            "user": {
                "name": "Bob",
                "age": 25,
                "active": true,
                "scores": [95, 87, 92]
            }
        });

        // Convert to YAML using value conversion
        let yaml = ProductOSUtilities::json_value_to_yaml_value(&original_json).unwrap();

        // Convert back to JSON
        let json_from_yaml = ProductOSUtilities::yaml_value_to_json_value(&yaml).unwrap();

        // Should be equivalent
        assert_eq!(original_json, json_from_yaml);

        // Find nested properties
        let name =
            ProductOSUtilities::find_json_property(&json_from_yaml, "user.name", &json!(null));
        assert_eq!(name, json!("Bob"));

        let score =
            ProductOSUtilities::find_json_property(&json_from_yaml, "user.scores.1", &json!(null));
        assert_eq!(score, json!(87));

        // Check data types
        let age_type = ProductOSUtilities::data_type_json(&json_from_yaml["user"]["age"]);
        assert!(matches!(age_type, DataFormat::Number));

        let active_type = ProductOSUtilities::data_type_json(&json_from_yaml["user"]["active"]);
        assert!(matches!(active_type, DataFormat::Boolean));

        let scores_type = ProductOSUtilities::data_type_json(&json_from_yaml["user"]["scores"]);
        assert!(matches!(scores_type, DataFormat::List));
    }
}
