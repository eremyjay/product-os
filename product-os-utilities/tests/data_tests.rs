//! Tests for Data module types and operations

#[cfg(feature = "data")]
mod data_types {
    use chrono::{TimeZone, Utc};
    use product_os_utilities::data::{Data, DataFormat};

    #[test]
    fn test_data_text() {
        let data = Data::Text("Hello".to_string());
        match data {
            Data::Text(s) => assert_eq!(s, "Hello"),
            _ => panic!("Expected Text variant"),
        }
    }

    #[test]
    fn test_data_number() {
        let data = Data::Number(42.5);
        match data {
            Data::Number(n) => assert_eq!(n, 42.5),
            _ => panic!("Expected Number variant"),
        }
    }

    #[test]
    fn test_data_integer() {
        let data = Data::Integer(42);
        match data {
            Data::Integer(i) => assert_eq!(i, 42),
            _ => panic!("Expected Integer variant"),
        }
    }

    #[test]
    fn test_data_unsigned_integer() {
        let data = Data::UnsignedInteger(42);
        match data {
            Data::UnsignedInteger(u) => assert_eq!(u, 42),
            _ => panic!("Expected UnsignedInteger variant"),
        }
    }

    #[test]
    fn test_data_boolean() {
        let data = Data::Boolean(true);
        match data {
            Data::Boolean(b) => assert!(b),
            _ => panic!("Expected Boolean variant"),
        }
    }

    #[test]
    fn test_data_date() {
        let now = Utc.timestamp_opt(1_700_000_000, 0).single().unwrap();
        let data = Data::Date(now);
        match data {
            Data::Date(d) => assert_eq!(d.timestamp(), now.timestamp()),
            _ => panic!("Expected Date variant"),
        }
    }

    #[test]
    fn test_data_binary() {
        let bytes = vec![1, 2, 3, 4];
        let data = Data::Binary(bytes.clone());
        match data {
            Data::Binary(b) => assert_eq!(b, bytes),
            _ => panic!("Expected Binary variant"),
        }
    }

    #[test]
    fn test_data_base64() {
        let b64 = "SGVsbG8=".to_string();
        let data = Data::Base64(b64.clone());
        match data {
            Data::Base64(s) => assert_eq!(s, b64),
            _ => panic!("Expected Base64 variant"),
        }
    }

    #[test]
    fn test_data_json() {
        use serde_json::json;
        let json_val = json!({"key": "value"});
        let data = Data::JSON(json_val.clone());
        match data {
            Data::JSON(j) => assert_eq!(j, json_val),
            _ => panic!("Expected JSON variant"),
        }
    }

    #[test]
    fn test_data_yaml() {
        let yaml_val: serde_yaml::Value = serde_yaml::from_str("key: value").unwrap();
        let data = Data::YAML(yaml_val.clone());
        match data {
            Data::YAML(y) => assert_eq!(y, yaml_val),
            _ => panic!("Expected YAML variant"),
        }
    }

    #[test]
    fn test_data_xml() {
        let xml = "<root>test</root>".to_string();
        let data = Data::XML(xml.clone());
        match data {
            Data::XML(x) => assert_eq!(x, xml),
            _ => panic!("Expected XML variant"),
        }
    }

    #[test]
    fn test_data_list() {
        use serde_json::json;
        let list = vec![json!(1), json!(2), json!(3)];
        let data = Data::List(list.clone());
        match data {
            Data::List(l) => assert_eq!(l.len(), 3),
            _ => panic!("Expected List variant"),
        }
    }

    #[test]
    fn test_data_nothing() {
        let data = Data::Nothing;
        assert!(matches!(data, Data::Nothing));
    }

    #[test]
    fn test_data_invalid() {
        let data = Data::Invalid;
        assert!(matches!(data, Data::Invalid));
    }

    #[test]
    fn test_data_clone() {
        let data1 = Data::Text("Clone test".to_string());
        let data2 = data1.clone();
        match (&data1, &data2) {
            (Data::Text(s1), Data::Text(s2)) => assert_eq!(s1, s2),
            _ => panic!("Clone failed"),
        }
    }

    #[test]
    fn test_data_format_variants() {
        assert!(matches!(DataFormat::Map, DataFormat::Map));
        assert!(matches!(DataFormat::Text, DataFormat::Text));
        assert!(matches!(DataFormat::Number, DataFormat::Number));
        assert!(matches!(DataFormat::Boolean, DataFormat::Boolean));
        assert!(matches!(DataFormat::Date, DataFormat::Date));
        assert!(matches!(DataFormat::XML, DataFormat::XML));
        assert!(matches!(DataFormat::JSON, DataFormat::JSON));
        assert!(matches!(DataFormat::YAML, DataFormat::YAML));
        assert!(matches!(DataFormat::List, DataFormat::List));
        assert!(matches!(DataFormat::Base64, DataFormat::Base64));
        assert!(matches!(DataFormat::Binary, DataFormat::Binary));
        assert!(matches!(DataFormat::Unknown, DataFormat::Unknown));
    }

    #[test]
    fn test_data_format_mime() {
        let mime = DataFormat::Mime("text/plain".to_string());
        match mime {
            DataFormat::Mime(s) => assert_eq!(s, "text/plain"),
            _ => panic!("Expected Mime variant"),
        }
    }

    #[test]
    fn test_data_format_option() {
        let opt = DataFormat::Option("some_value".to_string());
        match opt {
            DataFormat::Option(s) => assert_eq!(s, "some_value"),
            _ => panic!("Expected Option variant"),
        }
    }
}

#[cfg(feature = "data")]
mod data_equality {
    use product_os_utilities::data::Data;

    #[test]
    fn test_text_equality() {
        let data1 = Data::Text("Hello".to_string());
        let data2 = Data::Text("Hello".to_string());
        let data3 = Data::Text("World".to_string());

        assert_eq!(data1, data2);
        assert_ne!(data1, data3);
    }

    #[test]
    fn test_number_equality() {
        let data1 = Data::Number(42.0);
        let data2 = Data::Number(42.0);
        let data3 = Data::Number(43.0);

        assert_eq!(data1, data2);
        assert_ne!(data1, data3);
    }

    #[test]
    fn test_integer_equality() {
        let data1 = Data::Integer(42);
        let data2 = Data::Integer(42);
        let data3 = Data::Integer(43);

        assert_eq!(data1, data2);
        assert_ne!(data1, data3);
    }

    #[test]
    fn test_boolean_equality() {
        let data1 = Data::Boolean(true);
        let data2 = Data::Boolean(true);
        let data3 = Data::Boolean(false);

        assert_eq!(data1, data2);
        assert_ne!(data1, data3);
    }

    #[test]
    fn test_binary_equality() {
        let data1 = Data::Binary(vec![1, 2, 3]);
        let data2 = Data::Binary(vec![1, 2, 3]);
        let data3 = Data::Binary(vec![4, 5, 6]);

        assert_eq!(data1, data2);
        assert_ne!(data1, data3);
    }

    #[test]
    fn test_nothing_equality() {
        let data1 = Data::Nothing;
        let data2 = Data::Nothing;

        assert_eq!(data1, data2);
    }

    #[test]
    fn test_invalid_equality() {
        let data1 = Data::Invalid;
        let data2 = Data::Invalid;

        assert_eq!(data1, data2);
    }

    #[test]
    fn test_cross_type_text_number() {
        let text = Data::Text("42".to_string());
        let number = Data::Number(42.0);

        assert_eq!(text, number);
    }

    #[test]
    fn test_cross_type_text_integer() {
        let text = Data::Text("42".to_string());
        let integer = Data::Integer(42);

        assert_eq!(text, integer);
    }

    #[test]
    fn test_cross_type_number_integer() {
        let number = Data::Number(42.0);
        let integer = Data::Integer(42);

        assert_eq!(number, integer);
    }
}

/// B1: Tests for byte slice off-by-one fix (was [0..7], now [0..8])
/// Ensures binary/number conversions don't panic on short input
/// and correctly handle 8-byte data.
#[cfg(feature = "data")]
mod b1_byte_slice_tests {
    use product_os_utilities::data::Data;

    #[test]
    fn test_number_binary_equality_8_bytes() {
        let n: f64 = 42.0;
        let bytes = n.to_be_bytes().to_vec();
        assert_eq!(bytes.len(), 8);
        assert_eq!(Data::Number(n), Data::Binary(bytes));
    }

    #[test]
    fn test_integer_binary_equality_8_bytes() {
        let n: i64 = 42;
        let bytes = n.to_be_bytes().to_vec();
        assert_eq!(bytes.len(), 8);
        assert_eq!(Data::Integer(n), Data::Binary(bytes));
    }

    #[test]
    fn test_unsigned_integer_binary_equality_8_bytes() {
        let n: u64 = 42;
        let bytes = n.to_be_bytes().to_vec();
        assert_eq!(bytes.len(), 8);
        assert_eq!(Data::UnsignedInteger(n), Data::Binary(bytes));
    }

    #[test]
    fn test_binary_too_short_does_not_panic_number() {
        let short_bytes = vec![1, 2, 3, 4, 5, 6, 7]; // 7 bytes, not 8
        assert_ne!(Data::Number(42.0), Data::Binary(short_bytes));
    }

    #[test]
    fn test_binary_too_short_does_not_panic_integer() {
        let short_bytes = vec![1, 2, 3]; // 3 bytes
        assert_ne!(Data::Integer(42), Data::Binary(short_bytes));
    }

    #[test]
    fn test_binary_too_short_does_not_panic_unsigned() {
        let short_bytes = vec![]; // 0 bytes
        assert_ne!(Data::UnsignedInteger(42), Data::Binary(short_bytes));
    }

    #[test]
    fn test_binary_empty_does_not_panic() {
        let empty = vec![];
        assert_ne!(Data::Number(1.0), Data::Binary(empty.clone()));
        assert_ne!(Data::Integer(1), Data::Binary(empty.clone()));
        assert_ne!(Data::UnsignedInteger(1), Data::Binary(empty));
    }

    #[test]
    fn test_base64_too_short_does_not_panic() {
        use base64::Engine;
        let short = base64::engine::general_purpose::STANDARD_NO_PAD.encode(&[1, 2, 3]);
        assert_ne!(Data::Number(42.0), Data::Base64(short.clone()));
        assert_ne!(Data::Integer(42), Data::Base64(short.clone()));
        assert_ne!(Data::UnsignedInteger(42), Data::Base64(short));
    }
}

/// B2: Tests for Boolean PartialEq logic fix
/// The original code had nested match logic that produced incorrect results.
#[cfg(feature = "data")]
mod b2_boolean_equality_tests {
    use product_os_utilities::data::Data;

    #[test]
    fn test_bool_true_eq_number_nonzero() {
        assert_eq!(Data::Boolean(true), Data::Number(1.0));
        assert_eq!(Data::Boolean(true), Data::Number(42.0));
    }

    #[test]
    fn test_bool_false_eq_number_zero() {
        assert_eq!(Data::Boolean(false), Data::Number(0.0));
    }

    #[test]
    fn test_bool_true_ne_number_zero() {
        assert_ne!(Data::Boolean(true), Data::Number(0.0));
    }

    #[test]
    fn test_bool_false_ne_number_nonzero() {
        assert_ne!(Data::Boolean(false), Data::Number(1.0));
    }

    #[test]
    fn test_bool_eq_integer() {
        assert_eq!(Data::Boolean(true), Data::Integer(1));
        assert_eq!(Data::Boolean(true), Data::Integer(42));
        assert_eq!(Data::Boolean(false), Data::Integer(0));
        assert_ne!(Data::Boolean(true), Data::Integer(0));
        assert_ne!(Data::Boolean(false), Data::Integer(1));
    }

    #[test]
    fn test_bool_eq_unsigned_integer() {
        assert_eq!(Data::Boolean(true), Data::UnsignedInteger(1));
        assert_eq!(Data::Boolean(false), Data::UnsignedInteger(0));
        assert_ne!(Data::Boolean(true), Data::UnsignedInteger(0));
        assert_ne!(Data::Boolean(false), Data::UnsignedInteger(1));
    }

    #[test]
    fn test_bool_eq_text() {
        assert_eq!(Data::Boolean(true), Data::Text("true".to_string()));
        assert_eq!(Data::Boolean(false), Data::Text("false".to_string()));
        assert_eq!(Data::Boolean(false), Data::Text("0".to_string()));
        assert_eq!(Data::Boolean(false), Data::Text("0.0".to_string()));
        assert_ne!(Data::Boolean(true), Data::Text("false".to_string()));
    }

    #[test]
    fn test_bool_eq_json() {
        assert_eq!(Data::Boolean(true), Data::JSON(serde_json::json!(true)));
        assert_eq!(Data::Boolean(false), Data::JSON(serde_json::json!(false)));
        assert_ne!(Data::Boolean(true), Data::JSON(serde_json::json!(false)));
    }

    #[test]
    fn test_bool_eq_nothing_and_invalid() {
        assert_eq!(Data::Boolean(false), Data::Nothing);
        assert_eq!(Data::Boolean(false), Data::Invalid);
        assert_ne!(Data::Boolean(true), Data::Nothing);
        assert_ne!(Data::Boolean(true), Data::Invalid);
    }
}

/// Tests for cross-type equality with UnsignedInteger overflow safety
#[cfg(feature = "data")]
mod cross_type_overflow_tests {
    use product_os_utilities::data::Data;

    #[test]
    fn test_integer_unsigned_integer_in_range() {
        assert_eq!(Data::Integer(42), Data::UnsignedInteger(42));
        assert_eq!(Data::Integer(0), Data::UnsignedInteger(0));
    }

    #[test]
    fn test_integer_unsigned_integer_overflow() {
        // u64::MAX cannot fit in i64, should return false (not wrap)
        assert_ne!(Data::Integer(42), Data::UnsignedInteger(u64::MAX));
    }

    #[test]
    fn test_integer_negative_vs_unsigned() {
        assert_ne!(Data::Integer(-1), Data::UnsignedInteger(0));
        assert_ne!(Data::Integer(-1), Data::UnsignedInteger(u64::MAX));
    }

    #[test]
    fn test_number_integer_cross_type() {
        assert_eq!(Data::Number(42.0), Data::Integer(42));
        assert_eq!(Data::Number(0.0), Data::Integer(0));
        assert_ne!(Data::Number(42.5), Data::Integer(42));
    }

    #[test]
    fn test_number_unsigned_integer_cross_type() {
        assert_eq!(Data::Number(42.0), Data::UnsignedInteger(42));
    }

    #[test]
    fn test_text_nothing_case_insensitive() {
        assert_eq!(Data::Text("nothing".to_string()), Data::Nothing);
        assert_eq!(Data::Text("Nothing".to_string()), Data::Nothing);
        assert_eq!(Data::Text("NOTHING".to_string()), Data::Nothing);
    }

    #[test]
    fn test_text_invalid_case_insensitive() {
        assert_eq!(Data::Text("invalid".to_string()), Data::Invalid);
        assert_eq!(Data::Text("Invalid".to_string()), Data::Invalid);
        assert_eq!(Data::Text("INVALID".to_string()), Data::Invalid);
    }
}

/// Tests for Binary/Base64 equality with slice comparisons
#[cfg(feature = "data")]
mod binary_slice_equality_tests {
    use product_os_utilities::data::Data;

    #[test]
    fn test_binary_text_equality() {
        let text = "hello";
        assert_eq!(
            Data::Binary(text.as_bytes().to_vec()),
            Data::Text(text.to_string())
        );
    }

    #[test]
    fn test_binary_nothing_equality() {
        assert_eq!(Data::Binary(b"nothing".to_vec()), Data::Nothing);
    }

    #[test]
    fn test_binary_invalid_equality() {
        assert_eq!(Data::Binary(b"invalid".to_vec()), Data::Invalid);
    }

    #[test]
    fn test_binary_boolean_equality() {
        assert_eq!(Data::Binary(vec![1]), Data::Boolean(true));
        assert_eq!(Data::Binary(vec![0]), Data::Boolean(false));
        assert_ne!(Data::Binary(vec![2]), Data::Boolean(true));
    }

    #[test]
    fn test_base64_binary_roundtrip() {
        use base64::Engine;
        let data = vec![1u8, 2, 3, 4, 5];
        let encoded = base64::engine::general_purpose::STANDARD_NO_PAD.encode(&data);
        assert_eq!(Data::Binary(data), Data::Base64(encoded));
    }
}

#[cfg(feature = "data")]
mod data_serialization {
    use product_os_utilities::data::{Data, DataFormat};
    use serde_json;

    #[test]
    fn test_serialize_data_text() {
        let data = Data::Text("Hello".to_string());
        let json = serde_json::to_string(&data).unwrap();
        assert!(json.contains("Hello"));
    }

    #[test]
    fn test_deserialize_data_text() {
        let json = r#"{"text":"Hello"}"#;
        let data: Data = serde_json::from_str(json).unwrap();
        match data {
            Data::Text(s) => assert_eq!(s, "Hello"),
            _ => panic!("Expected Text variant"),
        }
    }

    #[test]
    fn test_serialize_data_format() {
        let format = DataFormat::JSON;
        let json = serde_json::to_string(&format).unwrap();
        assert!(json.contains("json"));
    }

    #[test]
    fn test_deserialize_data_format() {
        let json = r#""json""#;
        let format: DataFormat = serde_json::from_str(json).unwrap();
        assert!(matches!(format, DataFormat::JSON));
    }

    #[test]
    fn test_roundtrip_serialization() {
        let original = Data::Number(42.5);
        let json = serde_json::to_string(&original).unwrap();
        let deserialized: Data = serde_json::from_str(&json).unwrap();
        assert_eq!(original, deserialized);
    }
}
