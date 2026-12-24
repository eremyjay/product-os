# Product OS USB MITM

[![Crates.io](https://img.shields.io/crates/v/product-os-usb-mitm)](https://crates.io/crates/product-os-usb-mitm)
[![Documentation](https://docs.rs/product-os-usb-mitm/badge.svg)](https://docs.rs/product-os-usb-mitm)
[![Rust 1.85+](https://img.shields.io/badge/rust-1.85%2B-orange.svg)](https://www.rust-lang.org)
[![License: Apache-2.0](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](https://www.apache.org/licenses/LICENSE-2.0)

[Source on GitHub](https://github.com/eremyjay/product-os/tree/main/product-os-usb-mitm)

`product-os-usb-mitm` is an experimental Linux USB gadget program for printing and data transfer. It registers a gadget, reports endpoint details, and exchanges data. It does not provide a transparent relay or a production printer bridge.

## Safety and platform requirements

The binary calls `usb_gadget::remove_all()` before registering its gadget, removing existing USB gadget configurations. Use it only on an authorized, dedicated Linux device with USB gadget support. Avoid running it on production hosts or devices serving other gadget functions.

## Installation

The package provides a binary rather than a Rust library. Install the published release with:

```bash
cargo install product-os-usb-mitm --version 0.0.4
```

The crate has no optional Cargo features.

## License

Licensed under [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0).
