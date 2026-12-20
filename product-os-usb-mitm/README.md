# Product OS : USB MITM

Package version in this checkout: `0.0.2`.

[![Crates.io](https://img.shields.io/crates/v/product-os-usb-mitm)](https://crates.io/crates/product-os-usb-mitm)
[![Documentation](https://docs.rs/product-os-usb-mitm/badge.svg)](https://docs.rs/product-os-usb-mitm)
[![Rust 1.69+](https://img.shields.io/badge/rust-1.69%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-usb-mitm)

`product-os-usb-mitm` is an experimental Linux USB-gadget test program for exploring USB printing and data-transfer relays. The current binary registers a custom gadget, reports endpoint details, and exchanges test data. It is not yet a transparent USB man-in-the-middle or a production printer bridge.

## Safety and platform requirements

The binary calls `usb_gadget::remove_all()` before registering its gadget. This removes existing USB gadget configurations on the device. Run it only on a dedicated Linux test device with USB gadget support and with authorization to change its gadget configuration. Do not run it on a production host or a device serving other USB gadget functions.

## Installation

The package provides a binary rather than a Rust library. Install the published release with:

```bash
cargo install product-os-usb-mitm --version 0.0.1
```

The crate has no optional Cargo features.

## Development

Build and inspect the package without starting the USB gadget:

```bash
cargo check --release --manifest-path product-os-usb-mitm/Cargo.toml
cargo test --release --manifest-path product-os-usb-mitm/Cargo.toml
```

## Testing

Run this crate’s checks from its package directory:

```bash
cargo test --release --package product-os-usb-mitm
cargo check --release --package product-os-usb-mitm
```

## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
