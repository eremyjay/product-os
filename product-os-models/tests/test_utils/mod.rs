//! Shared test utilities for the product-os-models test suite.
//!
//! Provides:
//! - **Fixtures**: Small, deterministic datasets for testing
//! - **Mocks**: Mock implementations of storage traits and loggers
//! - **Assertions**: Common assertion helpers for ML workflows
//!
//! # Usage
//!
//! ```rust,ignore
//! mod test_utils;
//! use test_utils::fixtures;
//! use test_utils::mocks::TestLogger;
//! use test_utils::assertions;
//! ```

#![allow(dead_code)]

pub mod assertions;
pub mod fixtures;
pub mod mocks;
