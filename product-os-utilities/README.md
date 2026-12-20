# Product OS : Utilities

[![Crates.io](https://img.shields.io/crates/v/product-os-utilities)](https://crates.io/crates/product-os-utilities)
[![Documentation](https://docs.rs/product-os-utilities/badge.svg)](https://docs.rs/product-os-utilities)
[![Rust 1.80+](https://img.shields.io/badge/rust-1.80%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-utilities)

File, networking, data conversion, JSON, and YAML utilities.

## Feature Flags

### Core Features (`no_std` compatible)

- **`default`** - Minimal `no_std` support with alloc
- **`text`** - Text manipulation utilities
- **`json`** - JSON processing and utilities

### Standard Library Features (require `std`)

- **`files`** - File system operations
- **`networking_std`** - Basic networking (socket addresses, DNS)
- **`networking_advanced`** - Advanced networking (interface enumeration)
- **`logging_std`** - Logging setup with tracing
- **`data`** - Data types and conversions
- **`yaml`** - YAML parsing and conversion
- **`xml`** - XML parsing and validation
- **`content`** - Content type detection

### Combined Features

- **`all`** - Enables all features (requires `std`)
- **`logging`** - Logging utilities with `alloc` support
- **`networking`** - Product OS network types and helpers


## Installation

```toml
[dependencies]
product-os-utilities = "0.0.38"
```

For a `no_std` build, disable default features and select the APIs you need:

```toml
[dependencies]
product-os-utilities = { version = "0.0.38", default-features = false, features = ["json", "text"] }
```

## Documentation

Full API documentation is available at [docs.rs/product-os-utilities](https://docs.rs/product-os-utilities).

## Quick Start

### JSON Property Finding

```rust
use product_os_utilities::ProductOSUtilities;
use serde_json::json;

let data = json!({
    "user": {
        "name": "Alice",
        "profile": {
            "age": 30,
            "email": "alice@example.com"
        }
    }
});

// Find nested properties using dot notation
let name = ProductOSUtilities::find_json_property(&data, "user.name", &json!(null));
assert_eq!(name, json!("Alice"));

let email = ProductOSUtilities::find_json_property(&data, "user.profile.email", &json!(null));
assert_eq!(email, json!("alice@example.com"));
```

### YAML to JSON Conversion

```rust
use product_os_utilities::ProductOSUtilities;

let yaml_str = r#"
application:
  name: MyApp
  version: 1.0.0
  settings:
    debug: true
    port: 8080
"#;

// Parse YAML
let yaml = ProductOSUtilities::string_to_yaml(yaml_str).unwrap();

// Convert to JSON
let json = ProductOSUtilities::yaml_value_to_json_value(&yaml).unwrap();

println!("App name: {}", json["application"]["name"]);
```

### File Operations

```rust
use product_os_utilities::ProductOSUtilities;

// Get current working directory
let cwd = ProductOSUtilities::get_current_working_dir();
println!("Current directory: {}", cwd);

// List files in a directory
let files = ProductOSUtilities::get_file_list("src").unwrap();
for file in files {
    println!("Found: {}", file);
}
```

### Network Configuration

```rust
use product_os_utilities::ProductOSUtilities;

// Get socket address for localhost
let addr = ProductOSUtilities::get_socket_address("127.0.0.1", 8080, false);
println!("Server will bind to: {}", addr);

// Get socket address for all interfaces
let addr_all = ProductOSUtilities::get_socket_address("0.0.0.0", 8080, true);
println!("Listen on all interfaces: {}", addr_all);
```

With `networking_std`, socket-address helpers also expose `*_with_log_trace`
variants. These emit bounded fallback events through a
`product_os_log_trace::LogTrace` hook without recording the configured host or
resolver error. `product_os_utilities::events::ALL` lists this crate's event
descriptors.

### Data Type System

```rust
use product_os_utilities::data::{Data, DataFormat};
use chrono::Utc;

// Create different data types
let text = Data::Text("Hello, World!".to_string());
let number = Data::Number(42.5);
let integer = Data::Integer(42);
let boolean = Data::Boolean(true);
let date = Data::Date(Utc::now());

// Cross-type equality
let text_num = Data::Text("42".to_string());
assert_eq!(text_num, integer);
```

## Feature Combinations

| Feature Combination | Use Case | Requires Std |
|-------------------|----------|--------------|
| `default` | Minimal utilities | No |
| `json` | JSON processing | No |
| `json + yaml` | Data format conversion | Yes |
| `files + logging_std` | File operations with logging | Yes |
| `networking_std` | Basic networking | Yes |
| `all` | All functionality | Yes |

## API Documentation

### JSON Utilities

- `find_json_property` - Find nested properties using dot notation
- `is_number_json`, `is_integer_json`, `is_float_json` - Type checking
- `is_boolean_json`, `is_string_json`, `is_array_json` - More type checks
- `is_base64_json`, `is_date_json` - Format validation
- `data_type_json` - Detect data format

### YAML Utilities

- `yaml_to_string` - Convert YAML to string
- `string_to_yaml` - Parse YAML from string
- `find_yaml_property` - Find nested YAML properties
- `yaml_value_to_json_value` - Convert YAML to JSON
- `json_value_to_yaml_value` - Convert JSON to YAML

### File Operations

- `get_current_working_dir` - Get current directory
- `get_base_path` - Construct base path
- `get_file_list` - List files in directory
- `get_select_file` - Randomly select a file

### Network Operations

- `get_socket_address` - Get configured socket address
- `get_local_socket_address` - Get localhost socket
- `get_all_interfaces_socket_address` - Get all-interfaces socket
- `get_all_current_host_ip_addresses` - List host IP addresses (advanced)

### Text Utilities

- `text_indent` - Generate indentation strings

## Type System

The `data` feature provides a rich enum-based type system:

```rust
pub enum Data {
    Text(String),
    Number(f64),
    Integer(i64),
    UnsignedInteger(u64),
    Boolean(bool),
    Date(DateTime<Utc>),
    Time(DateTime<Utc>),
    Binary(Vec<u8>),
    Base64(String),
    JSON(serde_json::Value),
    YAML(serde_yaml::Value),
    XML(String),
    List(Vec<serde_json::Value>),
    // ... and more
}
```

### Cross-Type Equality

The `Data` enum implements intelligent cross-type equality:

```rust
let text = Data::Text("42".to_string());
let integer = Data::Integer(42);
let number = Data::Number(42.0);

assert_eq!(text, integer);
assert_eq!(text, number);
assert_eq!(integer, number);
```

## Examples

### Complete Data Pipeline

```rust
use product_os_utilities::{ProductOSUtilities, data::DataFormat};
use serde_json::json;

// Start with JSON
let data = json!({
    "user": {
        "name": "Bob",
        "age": 25,
        "scores": [95, 87, 92]
    }
});

// Convert to YAML
let yaml = ProductOSUtilities::json_value_to_yaml_value(&data).unwrap();

// Convert back to JSON
let json_back = ProductOSUtilities::yaml_value_to_json_value(&yaml).unwrap();

// Find properties
let age = ProductOSUtilities::find_json_property(&json_back, "user.age", &json!(null));
let score = ProductOSUtilities::find_json_property(&json_back, "user.scores.1", &json!(null));

// Check data types
let age_type = ProductOSUtilities::data_type_json(&age);
assert!(matches!(age_type, DataFormat::Number));
```

### File Processing with Logging

```rust
use product_os_utilities::ProductOSUtilities;

// Setup logging
let subscriber = ProductOSUtilities::define_logging(tracing::Level::INFO);
ProductOSUtilities::set_global_logger(subscriber);

// Process files
let files = ProductOSUtilities::get_file_list("src").unwrap();
tracing::info!("Found {} files", files.len());

for file in files {
    tracing::debug!("Processing: {}", file);
    // Process each file...
}
```

## Performance Considerations

- **JSON Property Finding**: Uses recursive traversal, suitable for moderate nesting depths
- **File Listing**: Uses walkdir with max depth 5 by default
- **YAML/JSON Conversions**: Allocate new structures
- **Regex Compilation**: Patterns are cached via `LazyLock` for better performance

## Security

- All public APIs use safe Rust
- No unsafe code in this crate
- Input validation on file paths and network addresses
- Uses well-audited dependencies (serde, serde_json, regex, etc.)

## Error Handling

Most functions return `Result<T, ProductOSError>`:

```rust
use product_os_utilities::{ProductOSUtilities, ProductOSError};

fn process_config(path: &str) -> Result<(), ProductOSError> {
    let yaml_str = std::fs::read_to_string(path)
        .map_err(|e| ProductOSError::GenericError(e.to_string()))?;

    let yaml = ProductOSUtilities::string_to_yaml(&yaml_str)?;

    // Process yaml...

    Ok(())
}
```

## Dependencies

Key dependencies (feature-gated):

- `serde`, `serde_json` - JSON serialization
- `serde_yaml` - YAML support
- `regex` - Pattern matching
- `chrono` - Date/time handling
- `walkdir` - Directory traversal
- `dns-lookup` - DNS resolution
- `pnet` - Network interface enumeration
- `product-os-security` - Cryptographic utilities
- `product-os-net` - Network types

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

### Socket fallback diagnostics

Hook-aware socket helpers report a required operation, reason, reviewed explanation,
and selected fallback scope (`loopback` or `all_interfaces`). These events describe
address selection; they do not imply that a listener successfully bound. The legacy
standalone emitter uses `unspecified` when its arguments do not establish the scope.
Configured IP literals bypass DNS. Hostname resolution preserves timeout, permission,
unavailable-resolver, invalid-input, empty-result, and other-failure distinctions
without copying hostnames, addresses, ports, or OS error text into logs. The default
tracing utilities/server policies retain these fields at Warn. Enable `networking_std`
for the producer and pass the host's `LogTrace` to the hook-aware methods.

Interface discovery also has a hook-aware API. It emits interface/address counts at
Debug, or a Warn event with a reviewed explanation if no addresses are returned.
The platform enumerator does not expose failure causes, so empty results are not
claimed to prove a specific OS failure. Interface names and addresses stay out of
events; the legacy helper is silent unless the caller selects the hook-aware API.

### Mapping diagnostics

With the `data` feature enabled, `Mapping::new_with_log_trace` reports ignored
mapping directives and conversion failures through the supplied host hook.
Nested mappings use the same hook. Events contain reviewed reasons and guidance,
with no mapping names, keys, values or raw errors. The legacy constructor uses
a no-op hook. The default utilities policy emits these events at Warn.
