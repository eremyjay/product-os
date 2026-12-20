//! Tests for config_file feature and ProductOSConfig trait

#[cfg(feature = "config_file")]
mod tests {
    use product_os_configuration::{ConfigError, ProductOSConfig};
    use serde::{Deserialize, Serialize};
    use std::fs;
    use std::io::Write;

    #[derive(Clone, Debug, Default, Serialize, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct TestConfig {
        pub host: String,
        pub port: u16,
        pub debug_mode: bool,
    }

    impl ProductOSConfig for TestConfig {
        const SECTION_KEY: &'static str = "testService";

        fn validate(&self) -> Result<(), ConfigError> {
            let mut errors = Vec::new();
            if self.host.is_empty() {
                errors.push("host must not be empty".into());
            }
            if self.port == 0 {
                errors.push("port must be non-zero".into());
            }
            if errors.is_empty() {
                Ok(())
            } else {
                Err(ConfigError::ValidationError(errors))
            }
        }
    }

    #[test]
    fn test_from_file() {
        let config_json = r#"{"host": "localhost", "port": 8080, "debugMode": true}"#;

        let temp_file = "/tmp/test_pos_config_from_file.json";
        let mut file = fs::File::create(temp_file).expect("Failed to create temp file");
        file.write_all(config_json.as_bytes())
            .expect("Failed to write");
        drop(file);

        let config = TestConfig::from_file(temp_file).expect("Failed to load config");
        assert_eq!(config.host, "localhost");
        assert_eq!(config.port, 8080);
        assert!(config.debug_mode);

        fs::remove_file(temp_file).ok();
    }

    #[test]
    fn test_from_unified_file() {
        let config_json = r#"{
            "testService": {"host": "0.0.0.0", "port": 9090, "debugMode": false},
            "otherService": {"key": "value"}
        }"#;

        let temp_file = "/tmp/test_pos_config_unified.json";
        let mut file = fs::File::create(temp_file).expect("Failed to create temp file");
        file.write_all(config_json.as_bytes())
            .expect("Failed to write");
        drop(file);

        let config = TestConfig::from_unified_file(temp_file).expect("Failed to load config");
        assert_eq!(config.host, "0.0.0.0");
        assert_eq!(config.port, 9090);
        assert!(!config.debug_mode);

        fs::remove_file(temp_file).ok();
    }

    #[test]
    fn test_from_file_missing() {
        let result = TestConfig::from_file("/tmp/nonexistent_pos_config.json");
        assert!(result.is_err());
        match result.unwrap_err() {
            ConfigError::FileReadError(_) => {}
            other => panic!("Expected FileReadError, got {:?}", other),
        }
    }

    #[test]
    fn test_from_file_invalid_json() {
        let temp_file = "/tmp/test_pos_config_invalid.json";
        let mut file = fs::File::create(temp_file).expect("Failed to create temp file");
        file.write_all(b"{ invalid json }")
            .expect("Failed to write");
        drop(file);

        let result = TestConfig::from_file(temp_file);
        assert!(result.is_err());
        match result.unwrap_err() {
            ConfigError::ParseError(_) => {}
            other => panic!("Expected ParseError, got {:?}", other),
        }

        fs::remove_file(temp_file).ok();
    }

    #[test]
    fn test_from_unified_file_missing_section() {
        let config_json = r#"{"otherService": {"key": "value"}}"#;

        let temp_file = "/tmp/test_pos_config_missing_section.json";
        let mut file = fs::File::create(temp_file).expect("Failed to create temp file");
        file.write_all(config_json.as_bytes())
            .expect("Failed to write");
        drop(file);

        let result = TestConfig::from_unified_file(temp_file);
        assert!(result.is_err());
        match result.unwrap_err() {
            ConfigError::MissingSectionError(_) => {}
            other => panic!("Expected MissingSectionError, got {:?}", other),
        }

        fs::remove_file(temp_file).ok();
    }

    #[test]
    fn test_validate_success() {
        let config = TestConfig {
            host: "localhost".to_string(),
            port: 8080,
            debug_mode: false,
        };
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_validate_failure() {
        let config = TestConfig {
            host: String::new(),
            port: 0,
            debug_mode: false,
        };
        match config.validate() {
            Err(ConfigError::ValidationError(errors)) => {
                assert_eq!(errors.len(), 2);
            }
            other => panic!("Expected ValidationError with 2 errors, got {:?}", other),
        }
    }

    #[test]
    fn test_section_key() {
        assert_eq!(TestConfig::SECTION_KEY, "testService");
    }
}
