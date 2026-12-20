//! Legacy OpenVPN implementation using the `subprocess` crate.
//!
//! This module is preserved for reference purposes. The active implementation
//! in [`openvpn`](super::openvpn) uses `tokio::process::Command` instead.
//!
//! # Migration
//!
//! If you were depending on the subprocess-based implementation, switch to the
//! new async `openvpn` module which provides the same functionality with
//! proper async I/O and no blocking sleeps.

#![allow(dead_code)]
#![allow(deprecated)]

/// This module previously contained the OpenVPN implementation based on the
/// `subprocess` crate with `parking_lot::Mutex`. It has been replaced by an
/// async implementation using `tokio::process::Command` and `tokio::sync::Mutex`.
///
/// The old implementation had the following issues:
/// - Used `thread::sleep` which blocked the async runtime
/// - Used `parking_lot::Mutex` across await points
/// - Had duplicated output-checking logic in `connect()`
/// - Used unnecessary `r###"..."###` raw string literals
/// - Had an unreachable branch in `disconnect()`
/// - Did not reset `self.process = None` after kill
///
/// See git history for the full original source.
#[deprecated(since = "0.0.4", note = "Use the async openvpn module instead")]
pub struct OpenVPNLegacy;
