//! Authentication and temporary firewall access for TCP and UDP services.
//!
//! The crate separates packet authentication and lease policy from the
//! operating-system firewall adapter. It supports HMAC-SHA-256
//! single-packet authorization with Linux nftables / macOS PF adapters.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod auth;
pub mod config;
pub mod error;
pub mod firewall;
pub mod leases;
pub mod replay;

pub use auth::{AuthVerifier, KnockPacket, VerifiedLease};
pub use config::{Config, CredentialConfig, DaemonConfig, ServiceConfig, Transport};
pub use error::{Error, Result};
pub use firewall::{FirewallAdapter, LinuxNftables, MacPf};
pub use leases::{EffectiveLease, GrantChange, Lease, LeaseJournal};
pub use replay::{InstanceLock, ReplayStore};
