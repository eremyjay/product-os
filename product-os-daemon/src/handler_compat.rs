//! Deprecated compatibility module for consumers that used `async_trait`.
//!
//! This module re-exports the legacy handler trait under the historical
//! `JobHandler` name plus the current [`JobLogger`]. The legacy signature still
//! works through an adapter into the new [`crate::handler::JobContext`]-based
//! handler API.
//!
//! The `async-trait` crate is no longer a runtime dependency.

/// Re-export of [`crate::handler::LegacyJobHandler`].
///
/// Consumers previously using `#[async_trait] impl JobHandler` can switch their
/// import to `product_os_daemon::handler_compat::JobHandler` as a short-lived
/// compatibility path while migrating to [`crate::handler::JobHandler`].
#[deprecated(
    since = "0.0.2",
    note = "Use `product_os_daemon::handler::JobHandler` with `JobContext` directly."
)]
pub use crate::handler::LegacyJobHandler as JobHandler;

/// Re-export of [`crate::handler::JobLogger`].
///
/// See [`crate::handler::JobLogger`] for the updated trait signature.
#[deprecated(
    since = "0.0.1",
    note = "Use `product_os_daemon::handler::JobLogger` directly. The async-trait crate is no longer required."
)]
pub use crate::handler::JobLogger;
