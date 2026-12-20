//! # Product OS Net
//!
//! Re-exports networking types from `std::net` when `std` is enabled and from
//! [`no-std-net`](https://crates.io/crates/no-std-net) otherwise.
//!
//! ## Purpose
//!
//! Use these address types in libraries that support both standard and embedded
//! targets. Socket operations require `std`.
//!
//! ## Features
//!
//! - **`std`** (enabled by default): Use standard library's networking types from `std::net`.
//!   This provides full functionality including actual socket operations (binding, connecting, etc.).
//! - **No default features**: Use `no-std-net` for embedded environments. This provides the type
//!   definitions and serialization support without requiring the standard library.
//!
//! ## Available Types
//!
//! All types from `std::net` are re-exported when the `std` feature is enabled:
//!
//! - **IP Addresses**: [`IpAddr`], [`Ipv4Addr`], [`Ipv6Addr`]
//! - **Socket Addresses**: [`SocketAddr`], [`SocketAddrV4`], [`SocketAddrV6`]
//! - **TCP**: [`TcpListener`], [`TcpStream`] (std only)
//! - **UDP**: [`UdpSocket`] (std only)
//! - **Enums**: [`Shutdown`] (std only)
//! - **Traits**: [`ToSocketAddrs`] (std only)
//! - **Errors**: [`AddrParseError`] (std only)
//!
//! In `no_std` mode, only the address types and their associated methods are available.
//!
//! ## Usage Examples
//!
//! ### Basic Usage (with std)
//!
//! ```rust
//! use product_os_net::{IpAddr, Ipv4Addr, SocketAddr};
//!
//! // Create an IPv4 address
//! let ip = Ipv4Addr::new(192, 168, 1, 1);
//! assert_eq!(ip.octets(), [192, 168, 1, 1]);
//!
//! // Create a socket address
//! let socket_addr = SocketAddr::from(([127, 0, 0, 1], 8080));
//! assert_eq!(socket_addr.port(), 8080);
//! assert!(socket_addr.is_ipv4());
//! ```
//!
//! ### Using TCP (requires std feature)
//!
//! ```rust,no_run
//! # #[cfg(feature = "std")]
//! # {
//! use product_os_net::{TcpListener, SocketAddr};
//!
//! let listener = TcpListener::bind("127.0.0.1:8080").unwrap();
//! for stream in listener.incoming() {
//!     match stream {
//!         Ok(stream) => {
//!             println!("New connection: {}", stream.peer_addr().unwrap());
//!         }
//!         Err(e) => {
//!             eprintln!("Connection failed: {}", e);
//!         }
//!     }
//! }
//! # }
//! ```
//!
//! ### `no_std` Usage
//!
//! ```rust
//! // In your Cargo.toml:
//! // product-os-net = { version = "0.0.1", default-features = false }
//!
//! // In a no_std environment, you can use the same types
//! use product_os_net::{Ipv4Addr, SocketAddr};
//!
//! # #[cfg(feature = "std")] {
//! // Create and manipulate addresses without std
//! let ip = Ipv4Addr::new(10, 0, 0, 1);
//! let formatted = format!("{}", ip);
//! assert_eq!(formatted, "10.0.0.1");
//!
//! let addr = SocketAddr::from(([192, 168, 1, 1], 443));
//! assert_eq!(addr.port(), 443);
//! # }
//! ```
//!
//! ### Checking Special Addresses
//!
//! ```rust
//! use product_os_net::{Ipv4Addr, Ipv6Addr};
//!
//! // IPv4 checks
//! assert!(Ipv4Addr::new(127, 0, 0, 1).is_loopback());
//! assert!(Ipv4Addr::new(10, 0, 0, 1).is_private());
//! assert!(Ipv4Addr::new(224, 0, 0, 1).is_multicast());
//! assert!(Ipv4Addr::new(255, 255, 255, 255).is_broadcast());
//!
//! // IPv6 checks
//! assert!(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 1).is_loopback());
//! assert!(Ipv6Addr::new(0, 0, 0, 0, 0, 0, 0, 0).is_unspecified());
//! assert!(Ipv6Addr::new(0xff00, 0, 0, 0, 0, 0, 0, 1).is_multicast());
//! ```
//!
//! ## Migration Guide
//!
//! ### From `std::net`
//!
//! Replace the standard-library imports:
//! ```rust,ignore
//! use std::net::{IpAddr, SocketAddr};
//! ```
//!
//! with:
//! ```rust,ignore
//! use product_os_net::{IpAddr, SocketAddr};
//! ```
//!
//! Your code will work identically when the `std` feature is enabled (which is the default).
//!
//! ### From `no-std-net`
//!
//! Replace:
//! ```rust,ignore
//! use no_std_net::{IpAddr, SocketAddr};
//! ```
//!
//! with:
//! ```rust,ignore
//! use product_os_net::{IpAddr, SocketAddr};
//! ```
//!
//! Make sure to disable default features in your `Cargo.toml`:
//! ```toml
//! [dependencies]
//! product-os-net = { version = "0.0.1", default-features = false }
//! ```
//!
//! ## When to Use This Crate
//!
//! Use `product-os-net` when:
//! - You're writing a library that should work in both `std` and `no_std` environments
//! - You want to use standard networking types in embedded systems
//! - You need consistent networking type definitions across different environments
//! - You're building a cross-platform application that might target embedded devices
//!
//! ## Performance
//!
//! This crate introduces zero runtime overhead - it's purely a re-export layer. When compiled
//! with the `std` feature, you get exactly the same performance as using `std::net` directly.
//! In `no_std` mode, you get the lightweight type definitions from `no-std-net`.
//!
//! ## Platform Support
//!
//! - **std mode**: All platforms supported by Rust's standard library
//! - **`no_std` mode**: Any platform with `alloc` support
//!
//! ## See Also
//!
//! - [`std::net`](https://doc.rust-lang.org/std/net/) - Standard library networking (std mode)
//! - [`no-std-net`](https://crates.io/crates/no-std-net) - `no_std` networking types (`no_std` mode)

#![cfg_attr(not(feature = "std"), no_std)]
#![warn(missing_docs)]
#![warn(clippy::all)]
#![warn(clippy::pedantic)]
#![allow(clippy::module_name_repetitions)]
#![cfg_attr(docsrs, feature(doc_cfg))]

// Re-export from no-std-net when std feature is disabled
/// When the `std` feature is disabled, all networking types come from the `no-std-net` crate.
/// This provides IP address types and socket address types that work in `no_std` environments.
#[cfg(not(feature = "std"))]
#[cfg_attr(docsrs, doc(cfg(not(feature = "std"))))]
pub use no_std_net::*;

// Re-export from std::net when std feature is enabled
/// When the `std` feature is enabled (default), all networking types come from `std::net`.
/// This provides full standard library networking functionality including actual socket operations.
#[cfg(feature = "std")]
#[cfg_attr(docsrs, doc(cfg(feature = "std")))]
pub use std::net::*;
