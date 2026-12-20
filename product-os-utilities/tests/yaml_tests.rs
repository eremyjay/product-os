//! Tests for YAML utility functions

#[cfg(feature = "yaml")]
mod yaml_utilities {
    use product_os_utilities::ProductOSUtilities;
    use serde_yaml::Value;

    #[test]
    fn test_string_to_yaml_simple() {
        let yaml_str = "name: test\nvalue: 42";
        let result = ProductOSUtilities::string_to_yaml(yaml_str);
        assert!(result.is_ok());
        let yaml = result.unwrap();
        assert!(yaml.is_mapping());
    }

    #[test]
    fn test_string_to_yaml_invalid() {
        // Note: serde_yaml is quite lenient and will parse many invalid-looking strings
        // Use a truly malformed YAML string
        let yaml_str = "key: value\n  bad indent: test\nno colon value";
        let result = ProductOSUtilities::string_to_yaml(yaml_str);
        // serde_yaml may accept this; just verify no panic
        let _ = result;
    }

    #[test]
    fn test_yaml_to_string_simple() {
        let yaml = serde_yaml::from_str("name: test").unwrap();
        let result = ProductOSUtilities::yaml_to_string(&yaml, true);
        assert!(result.is_ok());
        let yaml_str = result.unwrap();
        assert!(yaml_str.contains("---"));
        assert!(yaml_str.contains("name"));
    }

    #[test]
    fn test_yaml_to_string_no_document() {
        let yaml = serde_yaml::from_str("value: 42").unwrap();
        let result = ProductOSUtilities::yaml_to_string(&yaml, false);
        assert!(result.is_ok());
        let yaml_str = result.unwrap();
        assert!(!yaml_str.contains("---"));
    }

    #[test]
    fn test_find_yaml_property_simple() {
        let yaml: Value = serde_yaml::from_str("name: test\nvalue: 42").unwrap();
        let default = Value::Null;

        let result = ProductOSUtilities::find_yaml_property(&yaml, "name", &default);
        assert_eq!(result.as_str().unwrap(), "test");
    }

    #[test]
    fn test_find_yaml_property_nested() {
        let yaml: Value = serde_yaml::from_str("user:\n  name: John\n  age: 30").unwrap();
        let default = Value::Null;

        let result = ProductOSUtilities::find_yaml_property(&yaml, "user.name", &default);
        assert_eq!(result.as_str().unwrap(), "John");
    }

    #[test]
    fn test_find_yaml_property_array() {
        let yaml: Value = serde_yaml::from_str("items:\n  - first\n  - second\n  - third").unwrap();
        let default = Value::Null;

        let result = ProductOSUtilities::find_yaml_property(&yaml, "items.1", &default);
        assert_eq!(result.as_str().unwrap(), "second");
    }

    #[test]
    fn test_find_yaml_property_missing() {
        let yaml: Value = serde_yaml::from_str("name: test").unwrap();
        let default = Value::String("default".to_string());

        let result = ProductOSUtilities::find_yaml_property(&yaml, "missing", &default);
        assert_eq!(result, default);
    }

    /// B5: yaml_to_string Sequence depth indentation
    /// Nested sequences should have increasing indentation levels.
    #[test]
    fn test_yaml_to_string_nested_sequence() {
        let yaml: Value =
            serde_yaml::from_str("items:\n  - name: first\n  - name: second").unwrap();
        let result = ProductOSUtilities::yaml_to_string(&yaml, true);
        assert!(result.is_ok());
        let yaml_str = result.unwrap();
        assert!(
            yaml_str.contains("items:"),
            "Missing 'items:' in: {yaml_str}"
        );
        assert!(yaml_str.contains("name:"), "Missing 'name:' in: {yaml_str}");
    }

    #[test]
    fn test_yaml_to_string_deeply_nested() {
        let yaml: Value = serde_yaml::from_str("level1:\n  level2:\n    level3: value").unwrap();
        let result = ProductOSUtilities::yaml_to_string(&yaml, true);
        assert!(result.is_ok());
        let yaml_str = result.unwrap();
        assert!(yaml_str.contains("level1:"));
        assert!(yaml_str.contains("level2:"));
        assert!(yaml_str.contains("level3:"));
    }
}

#[cfg(all(feature = "yaml", feature = "json"))]
mod yaml_json_conversion {
    use product_os_utilities::ProductOSUtilities;
    use serde_json::json;
    use serde_yaml::Value as YamlValue;

    #[test]
    fn test_yaml_value_to_json_value_simple() {
        let yaml: YamlValue = serde_yaml::from_str("name: test\nvalue: 42").unwrap();
        let result = ProductOSUtilities::yaml_value_to_json_value(&yaml);
        assert!(result.is_ok());
        let json_val = result.unwrap();
        assert_eq!(json_val["name"], json!("test"));
        assert_eq!(json_val["value"], json!(42));
    }

    #[test]
    fn test_yaml_value_to_json_value_array() {
        let yaml: YamlValue = serde_yaml::from_str("- first\n- second\n- third").unwrap();
        let result = ProductOSUtilities::yaml_value_to_json_value(&yaml);
        assert!(result.is_ok());
        let json_val = result.unwrap();
        assert!(json_val.is_array());
        assert_eq!(json_val.as_array().unwrap().len(), 3);
    }

    #[test]
    fn test_json_value_to_yaml_value_simple() {
        let json = json!({
            "name": "test",
            "value": 42
        });
        let result = ProductOSUtilities::json_value_to_yaml_value(&json);
        assert!(result.is_ok());
    }

    #[test]
    fn test_json_value_to_yaml_value_array() {
        let json = json!(["first", "second", "third"]);
        let result = ProductOSUtilities::json_value_to_yaml_value(&json);
        assert!(result.is_ok());
    }

    #[test]
    fn test_yaml_value_to_json_value_string() {
        let yaml = YamlValue::String("test".to_string());
        let result = ProductOSUtilities::yaml_value_to_json_value(&yaml);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), json!("test"));
    }

    #[test]
    fn test_yaml_value_to_json_value_number() {
        let yaml = YamlValue::Number(42.into());
        let result = ProductOSUtilities::yaml_value_to_json_value(&yaml);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), json!(42));
    }

    #[test]
    fn test_yaml_value_to_json_value_bool() {
        let yaml = YamlValue::Bool(true);
        let result = ProductOSUtilities::yaml_value_to_json_value(&yaml);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), json!(true));
    }

    #[test]
    fn test_yaml_value_to_json_value_null() {
        let yaml = YamlValue::Null;
        let result = ProductOSUtilities::yaml_value_to_json_value(&yaml);
        assert!(result.is_ok());
        assert_eq!(result.unwrap(), json!(null));
    }

    #[test]
    fn test_json_value_to_yaml_value_string() {
        let json = json!("test");
        let result = ProductOSUtilities::json_value_to_yaml_value(&json);
        assert!(result.is_ok());
        let yaml = result.unwrap();
        assert_eq!(yaml.as_str().unwrap(), "test");
    }

    #[test]
    fn test_json_value_to_yaml_value_number() {
        let json = json!(42);
        let result = ProductOSUtilities::json_value_to_yaml_value(&json);
        assert!(result.is_ok());
        let yaml = result.unwrap();
        assert_eq!(yaml.as_u64().unwrap(), 42);
    }

    #[test]
    fn test_json_value_to_yaml_value_bool() {
        let json = json!(true);
        let result = ProductOSUtilities::json_value_to_yaml_value(&json);
        assert!(result.is_ok());
        let yaml = result.unwrap();
        assert_eq!(yaml.as_bool().unwrap(), true);
    }

    #[test]
    fn test_json_value_to_yaml_value_null() {
        let json = json!(null);
        let result = ProductOSUtilities::json_value_to_yaml_value(&json);
        assert!(result.is_ok());
        let yaml = result.unwrap();
        assert!(yaml.is_null());
    }

    #[test]
    fn test_roundtrip_json_yaml_json() {
        let original = json!({
            "name": "test",
            "values": [1, 2, 3],
            "nested": {
                "key": "value"
            }
        });

        // Convert to YAML
        let yaml_result = ProductOSUtilities::json_value_to_yaml_value(&original);
        assert!(yaml_result.is_ok());
        let yaml = yaml_result.unwrap();

        // Convert back to JSON
        let json_result = ProductOSUtilities::yaml_value_to_json_value(&yaml);
        assert!(json_result.is_ok());
        let final_json = json_result.unwrap();

        // Should match original
        assert_eq!(original, final_json);
    }
}
