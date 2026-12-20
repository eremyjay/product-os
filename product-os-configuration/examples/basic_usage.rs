//! Basic usage of the product-os-configuration helper crate
//!
//! This example demonstrates how to define a configuration struct using
//! the `ProductOSConfig` trait and the `product_os_config!` macro.

use product_os_configuration::{product_os_config, ConfigError, ProductOSConfig};

// Use the macro to apply standard serde attributes
product_os_config! {
    pub struct MyServiceConfig {
        pub port: u16,
        pub host: String,
        pub debug_mode: bool,
    }
}

impl Default for MyServiceConfig {
    fn default() -> Self {
        Self {
            port: 8080,
            host: String::from("localhost"),
            debug_mode: false,
        }
    }
}

impl ProductOSConfig for MyServiceConfig {
    const SECTION_KEY: &'static str = "myService";

    fn validate(&self) -> Result<(), ConfigError> {
        let mut errors = Vec::new();
        if self.port == 0 {
            errors.push("port must be non-zero".into());
        }
        if self.host.is_empty() {
            errors.push("host must not be empty".into());
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(ConfigError::ValidationError(errors))
        }
    }
}

fn main() {
    // Create config with defaults
    let config = MyServiceConfig::default();
    println!("Section key: {}", MyServiceConfig::SECTION_KEY);
    println!("Config: {:?}", config);

    // Validate the config
    match config.validate() {
        Ok(()) => println!("Configuration is valid"),
        Err(e) => println!("Validation error: {}", e),
    }

    // Serialize to JSON
    let json = serde_json::to_string_pretty(&config).unwrap();
    println!("Serialized (camelCase):\n{}", json);

    // Deserialize from JSON
    let json_input = r#"{"port": 9090, "host": "0.0.0.0", "debugMode": true}"#;
    let parsed: MyServiceConfig = serde_json::from_str(json_input).unwrap();
    println!("Parsed: {:?}", parsed);
}
