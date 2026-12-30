# Product OS Content Setup

[![Crates.io](https://img.shields.io/crates/v/product-os-content-setup)](https://crates.io/crates/product-os-content-setup)
[![Documentation](https://docs.rs/product-os-content-setup/badge.svg)](https://docs.rs/product-os-content-setup)
[![Rust 1.94+](https://img.shields.io/badge/rust-1.94%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-content-setup)

Imports local templates and assets into a Product OS content database.

## Feature flags

- `default = ["mime-detection"]` - Default features
- `mime-detection` - Enable MIME type detection via sniffing and extension guessing
- `full` - Enable all features

For minimal builds without MIME detection:

```toml
[dependencies]
product-os-content-setup = { version = "0.0.18", default-features = false }
```

## Installation

```toml
[dependencies]
product-os-content-setup = "0.0.18"
```

## Documentation

Full API documentation is available at [docs.rs/product-os-content-setup](https://docs.rs/product-os-content-setup).

## Overview

Content Setup imports templates, assets, and content from a directory into a Product OS content database.

## Features

- Import HTML templates, views, applets and CMS content.
- Import static assets such as JavaScript, CSS, fonts and images. MIME detection is optional.
- Configure error pages and generate unique content references.
- Validate paths, enforce file size limits and sanitize content.

## Usage

### Basic Setup

```rust
use std::sync::Arc;
use product_os_content_setup::setup_site_content_async;
use product_os_configuration::Configuration;
use product_os_store::ProductOSRelationalStore;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Initialize configuration
    let config = Configuration::default();
    
    // Create database store
    let store = Arc::new(ProductOSRelationalStore::new().await?);
    
    // Setup site content
    setup_site_content_async(config, store).await?;
    
    println!("Content setup complete!");
    Ok(())
}
```

### Content Directory Structure

Content Setup expects the following directory structure.

```
content/
├── assets/
│   ├── js/         # JavaScript files
│   ├── css/        # Stylesheets
│   ├── fonts/      # Font files
│   ├── images/     # Image files
│   └── files/      # Other static files
├── error/          # Error pages (404/, 500/, etc.)
│   ├── 404/
│   │   └── index.html
│   └── 500/
│       └── index.html
├── views/          # View templates
│   └── home/
│       ├── index.html
│       ├── sidebar.html
│       └── config.json
├── applets/        # Interactive applets
└── cms-content/    # CMS managed content
```

### Configuration

Configure content setup through your `Configuration` object:

```rust
use product_os_configuration::{Configuration, ContentSetup};

let mut config = Configuration::default();
let mut content_setup = ContentSetup::new();

content_setup.base_path = "/path/to/content".to_string();
content_setup.add_templates = true;
content_setup.add_javascript = true;
content_setup.add_stylesheet = true;
content_setup.add_fonts = true;
content_setup.add_images = true;
content_setup.add_files = true;
content_setup.add_error = true;
content_setup.add_views = true;
content_setup.add_applets = true;
content_setup.add_cms = true;
```

### Content with Template Overrides

Create a `config.json` in your content directory to specify template behavior:

```json
{
    "override": {
        "title": "template",
        "footer": "append",
        "header": "prepend",
        "sidebar": "asset"
    }
}
```

## Migration from v0.0.2

Content setup is now asynchronous. Replace the synchronous call with the awaited version.

**Deprecated**
```rust
setup_site_content(config, store);
```

**Recommended**
```rust
setup_site_content_async(config, store).await?;
```

## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

## Structured import diagnostics

Import events include the operation, stage, reason, outcome and explanation.
The shared tracing adapter covers `events::ALL`. Events exclude paths,
filenames, content, generated references and raw backend messages.

Filesystem and store failures retain typed causes. An import is not a single
transaction, so earlier writes may remain after a later failure.

Parsing reports malformed JSON, invalid override values and unknown modes as
degraded input. Valid overrides still apply. Unsupported text-file extensions
are skipped. Open and read failures return an error.

Asset summaries include elapsed time, `observed_files`, `asset_count` and
`skipped_paths`. The counts describe processed entries, not inserted rows.
Hidden and depth-filtered entries are excluded. An interrupted write may have
taken effect even when its outcome is unconfirmed.

Each site import carries a distinct operation ID alongside any inherited
request and trace context. Stage completion and interruption events include
elapsed milliseconds. A returned stage can include disabled work.
