#![warn(missing_docs)]
#![forbid(unsafe_code)]

//! Compatibility exports for the Product OS Log Trace tracing adapter.
//! New consumers can enable the `tracing` feature on `product-os-log-trace`.

pub use product_os_log_trace::tracing::*;

#[cfg(test)]
mod adapter_tests;
