//! Tests for JSON utility functions

#[cfg(feature = "json")]
mod json_utilities {
    use product_os_utilities::ProductOSUtilities;
    use serde_json::json;

    #[test]
    fn test_find_json_property_simple() {
        let obj = json!({
            "name": "test",
            "value": 42
        });

        let result = ProductOSUtilities::find_json_property(&obj, "name", &json!(null));
        assert_eq!(result, json!("test"));
    }

    #[test]
    fn test_find_json_property_nested() {
        let obj = json!({
            "user": {
                "name": "John",
                "age": 30
            }
        });

        let result = ProductOSUtilities::find_json_property(&obj, "user.name", &json!(null));
        assert_eq!(result, json!("John"));
    }

    #[test]
    fn test_find_json_property_array_index() {
        let obj = json!({
            "items": [10, 20, 30]
        });

        let result = ProductOSUtilities::find_json_property(&obj, "items.1", &json!(null));
        assert_eq!(result, json!(20));
    }

    #[test]
    fn test_find_json_property_deep_nested() {
        let obj = json!({
            "level1": {
                "level2": {
                    "level3": "deep_value"
                }
            }
        });

        let result =
            ProductOSUtilities::find_json_property(&obj, "level1.level2.level3", &json!(null));
        assert_eq!(result, json!("deep_value"));
    }

    #[test]
    fn test_find_json_property_missing() {
        let obj = json!({
            "name": "test"
        });

        let default = json!("default_value");
        let result = ProductOSUtilities::find_json_property(&obj, "missing", &default);
        assert_eq!(result, default);
    }

    #[test]
    fn test_is_number_json_number() {
        let val = json!(42);
        assert!(ProductOSUtilities::is_number_json(&val));
    }

    #[test]
    fn test_is_number_json_float() {
        let val = json!(3.14);
        assert!(ProductOSUtilities::is_number_json(&val));
    }

    #[test]
    fn test_is_number_json_string_number() {
        let val = json!("123");
        assert!(ProductOSUtilities::is_number_json(&val));
    }

    #[test]
    fn test_is_number_json_string_float() {
        let val = json!("45.67");
        assert!(ProductOSUtilities::is_number_json(&val));
    }

    #[test]
    fn test_is_number_json_negative() {
        let val = json!("-10");
        assert!(ProductOSUtilities::is_number_json(&val));
    }

    #[test]
    fn test_is_number_json_not_number() {
        let val = json!("not_a_number");
        assert!(!ProductOSUtilities::is_number_json(&val));
    }

    #[test]
    fn test_is_integer_json() {
        assert!(ProductOSUtilities::is_integer_json(&json!(42)));
        assert!(ProductOSUtilities::is_integer_json(&json!("123")));
        assert!(!ProductOSUtilities::is_integer_json(&json!(3.14)));
        assert!(!ProductOSUtilities::is_integer_json(&json!("3.14")));
    }

    #[test]
    fn test_is_float_json() {
        assert!(ProductOSUtilities::is_float_json(&json!(3.14)));
        assert!(ProductOSUtilities::is_float_json(&json!("3.14")));
        assert!(!ProductOSUtilities::is_float_json(&json!(42)));
    }

    #[test]
    fn test_is_boolean_json() {
        assert!(ProductOSUtilities::is_boolean_json(&json!(true)));
        assert!(ProductOSUtilities::is_boolean_json(&json!(false)));
        assert!(ProductOSUtilities::is_boolean_json(&json!(1)));
        assert!(ProductOSUtilities::is_boolean_json(&json!(0)));
        assert!(ProductOSUtilities::is_boolean_json(&json!("true")));
        assert!(ProductOSUtilities::is_boolean_json(&json!("false")));
        assert!(!ProductOSUtilities::is_boolean_json(&json!(2)));
        assert!(!ProductOSUtilities::is_boolean_json(&json!("maybe")));
    }

    #[test]
    fn test_is_base64_json() {
        // Valid base64 strings
        assert!(ProductOSUtilities::is_base64_json(&json!("SGVsbG8=")));
        assert!(ProductOSUtilities::is_base64_json(&json!("dGVzdA==")));

        // Invalid base64
        assert!(!ProductOSUtilities::is_base64_json(&json!("not base64!")));
        assert!(!ProductOSUtilities::is_base64_json(&json!(123)));
    }

    #[test]
    fn test_is_array_json() {
        assert!(ProductOSUtilities::is_array_json(&json!([1, 2, 3])));
        assert!(ProductOSUtilities::is_array_json(&json!([])));
        assert!(!ProductOSUtilities::is_array_json(&json!({})));
        assert!(!ProductOSUtilities::is_array_json(&json!("array")));
    }

    #[test]
    fn test_is_string_json() {
        assert!(ProductOSUtilities::is_string_json(&json!("hello")));
        assert!(!ProductOSUtilities::is_string_json(&json!(123)));
        assert!(!ProductOSUtilities::is_string_json(&json!(true)));
    }

    #[test]
    fn test_is_object_json() {
        assert!(ProductOSUtilities::is_object_json(&json!({"key": "value"})));
        assert!(ProductOSUtilities::is_object_json(&json!({})));
        assert!(!ProductOSUtilities::is_object_json(&json!([])));
        assert!(!ProductOSUtilities::is_object_json(&json!("object")));
    }

    #[test]
    fn test_is_null_json() {
        assert!(ProductOSUtilities::is_null_json(&json!(null)));
        assert!(!ProductOSUtilities::is_null_json(&json!("null")));
        assert!(!ProductOSUtilities::is_null_json(&json!(0)));
    }

    #[test]
    fn test_data_type_json_number() {
        use product_os_utilities::data::DataFormat;
        let val = json!(42);
        let dtype = ProductOSUtilities::data_type_json(&val);
        assert!(matches!(dtype, DataFormat::Number));
    }

    #[test]
    fn test_data_type_json_boolean() {
        use product_os_utilities::data::DataFormat;
        let val = json!(true);
        let dtype = ProductOSUtilities::data_type_json(&val);
        assert!(matches!(dtype, DataFormat::Boolean));
    }

    #[test]
    fn test_data_type_json_array() {
        use product_os_utilities::data::DataFormat;
        let val = json!([1, 2, 3]);
        let dtype = ProductOSUtilities::data_type_json(&val);
        assert!(matches!(dtype, DataFormat::List));
    }

    #[test]
    fn test_data_type_json_object() {
        use product_os_utilities::data::DataFormat;
        let val = json!({"key": "value"});
        let dtype = ProductOSUtilities::data_type_json(&val);
        assert!(matches!(dtype, DataFormat::JSON));
    }

    /// B7: is_xml_json should not return true for plain strings
    #[test]
    fn test_is_xml_json_plain_string_is_not_xml() {
        let plain = json!("hello world");
        assert!(!ProductOSUtilities::is_xml_json(&plain));
    }

    #[test]
    fn test_is_xml_json_valid_xml() {
        let xml = json!("<root><child>text</child></root>");
        assert!(ProductOSUtilities::is_xml_json(&xml));
    }

    #[test]
    fn test_is_xml_json_number_is_not_xml() {
        let num = json!(42);
        assert!(!ProductOSUtilities::is_xml_json(&num));
    }

    #[test]
    fn test_is_xml_json_empty_string_is_not_xml() {
        let empty = json!("");
        assert!(!ProductOSUtilities::is_xml_json(&empty));
    }

    #[test]
    fn test_is_xml_json_partial_tag_is_not_xml() {
        let partial = json!("<not-closed");
        assert!(!ProductOSUtilities::is_xml_json(&partial));
    }
}
