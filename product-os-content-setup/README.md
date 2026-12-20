# Product OS : Content Setup

[![Crates.io](https://img.shields.io/crates/v/product-os-content-setup)](https://crates.io/crates/product-os-content-setup)
[![Documentation](https://docs.rs/product-os-content-setup/badge.svg)](https://docs.rs/product-os-content-setup)
[![Rust 1.94+](https://img.shields.io/badge/rust-1.94%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-content-setup)

Imports local templates and assets into a Product OS content database.

## Feature Flags

- `default = ["mime-detection"]` - Default features
- `mime-detection` - Enable MIME type detection via sniffing and extension guessing
- `full` - Enable all features

For minimal builds without MIME detection:

```toml
[dependencies]
product-os-content-setup = { version = "0.0.12", default-features = false }
```


## Installation

```toml
[dependencies]
product-os-content-setup = "0.0.12"
```

Pin the version to match the crate `Cargo.toml` when using path or git dependencies.

## Documentation

Full API documentation is available at [docs.rs/product-os-content-setup](https://docs.rs/product-os-content-setup).


## Overview

Product OS : Content Setup provides the tooling to generate a content database based on content defined on local disk.


## Features

The importer handles the following content and assets.

- **Template Management**: Import and manage HTML templates with configurable elements
- **Asset Processing**: Handle JavaScript, CSS, fonts, images, and other static files with automatic MIME type detection
- **Content Organization**: Support for views, applets, and CMS content structures
- **Error Pages**: Custom error page setup (404, 500, etc.)
- **Security**: Built-in path validation, file size limits, and sanitization
- **Unique References**: Automatic generation of unique reference IDs for content items

## Installation

Use the Rust crate package manager [cargo](https://www.rust-lang.org/tools/install) to install Product OS : Content Setup.

```bash
cargo add product-os-content-setup
```

or add Product OS : Content Setup to your cargo.toml `[dependencies]` section.

```toml
[dependencies]
product-os-content-setup = "0.0.12"
```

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

The content setup expects the following directory structure:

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

The API has been updated to fix a critical issue. Update your code:

**Old (Deprecated):**
```rust
setup_site_content(config, store);
```

**New (Recommended):**
```rust
setup_site_content_async(config, store).await?;
```



## Documentation

Full API documentation is available at [docs.rs/product-os-content-setup](https://docs.rs/product-os-content-setup)

## Testing

Run the crate checks from its directory:

```bash
cargo test --release
cargo check --release
```


## License

This project is licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).

### Structured import diagnostics

Import events require operation, reason, outcome, and a reviewed explanation;
stage and processed-entry count are included where available. The shared tracing
adapter maps the complete `events::ALL` manifest. Stage and completion events use
Info; filesystem, write, reference lookup, and stopped-import events use Error.
Paths, filenames, asset content, generated references, and raw backend messages
are excluded from these fields.

Asset directory walking, metadata, opening, and reading, plus template opening
and text reading, now retain filesystem categories before compatibility errors
are returned. Database write/reference events preserve typed store causes;
template upsert returns the original store error rather than replacing it with a
formatted connection error. Aggregate stage failure says the import stopped and
points to preceding causal events; it does not mislabel every child failure as a
database write failure. Prior writes may remain applied because the whole import
is not one transaction.

Asset counts describe entries processed after the category finishes, not newly
created rows. Stage markers do not prove that a category ran or completed: disabled
categories may return immediately. Completion describes the configured enabled
stages. The deprecated runtime wrapper no longer emits a duplicate completion.

Remaining work includes exact partial-write counts, disabled/skipped decisions,
remaining path/metadata edge cases, collision
limits, duration/cancellation summaries, source/stack metadata, and deployment-host
hook/policy adoption. Raw compatibility errors returned to callers are not
sanitized for direct logging.


Content parsing now reports ignored input explicitly. Malformed/truncated JSON,
non-object configuration or override settings, non-string override values, and
unknown override modes emit Warn `operation.degraded` with an `ignored_count`.
Valid override entries still apply; invalid entries retain the previous skip
behavior. Unknown modes and invalid value types are counted separately, without
logging keys or values. Unsupported text-file extensions emit Debug
`operation.skipped`. Invalid text encoding and other open/read failures remain
Error and return failure rather than claiming an ordinary skip.

Content-directory metadata failures and non-UTF-8 paths are visible omissions.
A malformed content block is still omitted, and existing content-format selection
behavior is retained. Consequently, completion means the import returned, not that
every input was valid or applied; inspect preceding degradation events. Aggregate
partial-import counters and deeper metadata cause classification remain pending.

Asset-category summaries now include elapsed time, `observed_files`, `asset_count`
(successfully processed files), and `skipped_paths` (non-UTF-8 entries skipped before
metadata/processing). These are not insert counts or complete filesystem inventories;
hidden and depth-filtered entries are excluded. A processing failure emits an Error
`assets.failed` summary after its causal event, retaining prior confirmed progress.
A dropped category future emits Info `assets.interrupted` with an unconfirmed outcome.
Neither summary claims rollback; an unconfirmed in-flight write may have taken effect.
Disabled asset categories emit an explicit Debug skip without traversing the directory.

Tests cover real missing-root and successful-file imports plus partial-count guard
failure and dropping a pending guarded future. The latter tests exercise the guard,
not a live database transaction being cancelled. Whole-import totals across content
and template stages, exact omitted-item totals, and backend cancellation behavior
remain unverified.
