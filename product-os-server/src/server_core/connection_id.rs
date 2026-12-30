//! Process-local correlation for accepted HTTP connections.
extern crate std as real_std;
#[allow(unused_imports)]
use self::real_std::{
    borrow::ToOwned,
    boxed::Box,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use product_os_log_trace::Identifier;
use real_std::sync::atomic::{AtomicU64, Ordering};

static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);

/// A process-local identifier shared by requests on one accepted connection.
/// It carries no peer address and has no authentication or trust meaning.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConnectionId(Identifier);

impl ConnectionId {
    /// Allocate the next process-local connection identifier, if available.
    pub fn next() -> Option<Self> {
        let sequence = NEXT_CONNECTION
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
                value.checked_add(1)
            })
            .ok()?;
        let mut bytes = [0; 16];
        bytes[4..8].copy_from_slice(&real_std::process::id().to_be_bytes());
        bytes[8..].copy_from_slice(&sequence.to_be_bytes());
        Some(Self(Identifier(bytes)))
    }

    /// Returns the opaque value used in structured events.
    pub const fn identifier(self) -> Identifier {
        self.0
    }
}
