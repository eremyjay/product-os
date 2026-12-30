//! Bounded dispatch accounting independent of event output.

use crate::DispatchError;
use core::sync::atomic::{AtomicUsize, Ordering};

pub(crate) fn increment_saturating(counter: &AtomicUsize) {
    let mut value = counter.load(Ordering::Relaxed);
    loop {
        let next = value.saturating_add(1);
        if next == value {
            return;
        }
        match counter.compare_exchange_weak(value, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return,
            Err(observed) => value = observed,
        }
    }
}

/// Counters for one observed handle and its subsequent clones.
///
/// Counters saturate at `usize::MAX`, retain no event values, and never call a
/// hook. Hosts should inspect them through an independent health/metrics path.
#[derive(Debug)]
pub struct DispatchCounters {
    delivered: AtomicUsize,
    invalid_schema: AtomicUsize,
    hook_failed: AtomicUsize,
}

/// A point-in-time view of dispatch counters.
///
/// Fields are read independently; concurrent dispatch can advance a counter
/// between reads. Delivery means the hook returned success, not durable storage.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DispatchSnapshot {
    /// Validated events whose hook returned success (including explicit no-op hooks).
    pub delivered: usize,
    /// Events rejected before calling a hook because their schema was invalid.
    pub invalid_schema: usize,
    /// Validated events whose hook returned failure.
    pub hook_failed: usize,
}

impl DispatchCounters {
    /// Construct zeroed counters, including for allocator-free static storage.
    pub const fn new() -> Self {
        Self {
            delivered: AtomicUsize::new(0),
            invalid_schema: AtomicUsize::new(0),
            hook_failed: AtomicUsize::new(0),
        }
    }

    /// Read counters without emitting another event or invoking any callback.
    pub fn snapshot(&self) -> DispatchSnapshot {
        DispatchSnapshot {
            delivered: self.delivered.load(Ordering::Relaxed),
            invalid_schema: self.invalid_schema.load(Ordering::Relaxed),
            hook_failed: self.hook_failed.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn record(&self, result: Result<(), DispatchError>) {
        let counter = match result {
            Ok(()) => &self.delivered,
            Err(DispatchError::InvalidSchema(_)) => &self.invalid_schema,
            Err(DispatchError::HookFailed) => &self.hook_failed,
        };
        increment_saturating(counter);
    }
}

impl Default for DispatchCounters {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_saturate_instead_of_wrapping() {
        let counters = DispatchCounters::new();
        counters.hook_failed.store(usize::MAX, Ordering::Relaxed);
        counters.record(Err(DispatchError::HookFailed));
        assert_eq!(counters.snapshot().hook_failed, usize::MAX);
        assert_eq!(counters.snapshot().delivered, 0);
    }
}
