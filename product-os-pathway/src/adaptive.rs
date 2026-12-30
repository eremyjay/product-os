use crate::{AdmissionError, ConcurrencyLimit};
use std::{
    fmt,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

struct Controller {
    min: usize,
    max: usize,
    current: usize,
    target_ns: u128,
    warmup: usize,
    good_needed: usize,
    good: usize,
    revision: u64,
}

impl Controller {
    fn observe(&mut self, latency: Duration, overloaded: bool) {
        let sample = latency.as_nanos();
        let high = self.target_ns.saturating_add(self.target_ns / 10);
        let low = self.target_ns - self.target_ns / 10;
        if overloaded || sample > high {
            let decrease = (self.current / 4).max(1);
            self.current = self.current.saturating_sub(decrease).max(self.min);
            self.good = 0;
        } else if self.warmup > 0 {
            self.good = 0;
        } else if sample < low {
            self.good = self.good.saturating_add(1);
            if self.good >= self.good_needed {
                self.current = self.current.saturating_add(1).min(self.max);
                self.good = 0;
            }
        } else {
            self.good = 0;
        }
        self.warmup = self.warmup.saturating_sub(1);
    }

    fn observe_window(&mut self, samples: impl IntoIterator<Item = (Duration, bool)>) -> bool {
        let mut summary: Option<(Duration, bool)> = None;
        for (latency, overloaded) in samples {
            summary = Some(match summary {
                Some((maximum, any_overload)) => (maximum.max(latency), any_overload || overloaded),
                None => (latency, overloaded),
            });
        }
        if let Some((maximum, overloaded)) = summary {
            self.observe(maximum, overloaded);
            true
        } else {
            false
        }
    }
}

struct Shared {
    limit: ConcurrencyLimit,
    controller: Mutex<Controller>,
}

/// A cloneable feedback controller that adjusts a shared concurrency limit.
///
/// Callers supply completion latency and overload observations. Prefer
/// [`Self::observe_window`] when outcomes may arrive in delayed bursts: each
/// non-empty window causes at most one adjustment. The controller does not
/// collect metrics or choose window boundaries itself. Reducing capacity does
/// not revoke active permits; new work waits until usage drops below the target.
#[derive(Clone)]
pub struct AdaptiveConcurrency {
    shared: Arc<Shared>,
}

impl AdaptiveConcurrency {
    /// Attach a bounded additive-increase/multiplicative-decrease controller.
    ///
    /// `max` must not exceed the limit's configured maximum capacity. The
    /// controller starts the limit at `initial`, ignores good samples during
    /// `warmup_samples`, decreases by roughly one quarter on overload or
    /// latency above 110% of target, and increases by one after
    /// `good_samples_to_increase` consecutive observations below 90% of target.
    pub fn new(
        limit: ConcurrencyLimit,
        min: usize,
        max: usize,
        initial: usize,
        target: Duration,
        warmup_samples: usize,
        good_samples_to_increase: usize,
    ) -> Result<Self, AdaptiveLimitError> {
        if min == 0 {
            return Err(AdaptiveLimitError::ZeroMinimum);
        }
        if max < min {
            return Err(AdaptiveLimitError::InvalidBounds);
        }
        if initial < min || initial > max {
            return Err(AdaptiveLimitError::InitialOutOfBounds);
        }
        if target.is_zero() {
            return Err(AdaptiveLimitError::ZeroTarget);
        }
        if good_samples_to_increase == 0 {
            return Err(AdaptiveLimitError::ZeroRecoverySamples);
        }
        if max > limit.max_capacity() {
            return Err(AdaptiveLimitError::ExceedsLimitMaximum);
        }
        limit
            .set_capacity(initial)
            .map_err(AdaptiveLimitError::Admission)?;
        Ok(Self {
            shared: Arc::new(Shared {
                limit,
                controller: Mutex::new(Controller {
                    min,
                    max,
                    current: initial,
                    target_ns: target.as_nanos(),
                    warmup: warmup_samples,
                    good_needed: good_samples_to_increase,
                    good: 0,
                    revision: 0,
                }),
            }),
        })
    }

    /// Return a clone of the limit controlled by this feedback loop.
    pub fn limit(&self) -> ConcurrencyLimit {
        self.shared.limit.clone()
    }

    /// Current target capacity. This may exceed available capacity while old
    /// permits are still in use after a reduction.
    pub fn current(&self) -> usize {
        self.lock().current
    }

    /// Record one completion sample and apply the resulting capacity target.
    pub fn observe(&self, latency: Duration, overloaded: bool) -> Result<usize, AdmissionError> {
        {
            let mut controller = self.lock();
            controller.observe(latency, overloaded);
            controller.revision = controller.revision.wrapping_add(1);
        }
        self.apply_current()
    }

    /// Summarize a feedback window by its maximum latency and any overload.
    ///
    /// Empty windows are ignored. A non-empty window applies at most one
    /// controller adjustment regardless of its number of samples.
    pub fn observe_window(
        &self,
        samples: impl IntoIterator<Item = (Duration, bool)>,
    ) -> Result<usize, AdmissionError> {
        let changed = {
            let mut controller = self.lock();
            let changed = controller.observe_window(samples);
            if changed {
                controller.revision = controller.revision.wrapping_add(1);
            }
            changed
        };
        if changed {
            self.apply_current()
        } else {
            Ok(self.current())
        }
    }

    fn apply_current(&self) -> Result<usize, AdmissionError> {
        loop {
            let (revision, current) = {
                let controller = self.lock();
                (controller.revision, controller.current)
            };
            self.shared.limit.set_capacity(current)?;
            if self.lock().revision == revision {
                return Ok(current);
            }
        }
    }

    fn lock(&self) -> MutexGuard<'_, Controller> {
        self.shared
            .controller
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Invalid adaptive-concurrency controller configuration.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdaptiveLimitError {
    /// The lower capacity bound must be positive.
    ZeroMinimum,
    /// The maximum capacity must be at least the minimum.
    InvalidBounds,
    /// The starting capacity must be within the configured bounds.
    InitialOutOfBounds,
    /// The target latency must be positive.
    ZeroTarget,
    /// At least one good sample is required for each capacity increase.
    ZeroRecoverySamples,
    /// The adaptive maximum exceeds the attached limit's maximum capacity.
    ExceedsLimitMaximum,
    /// The initial capacity could not be applied to the attached limit.
    Admission(AdmissionError),
}

impl fmt::Display for AdaptiveLimitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ZeroMinimum => "adaptive concurrency minimum must be positive",
            Self::InvalidBounds => "adaptive concurrency maximum is below its minimum",
            Self::InitialOutOfBounds => "adaptive concurrency initial capacity is out of bounds",
            Self::ZeroTarget => "adaptive concurrency target latency must be positive",
            Self::ZeroRecoverySamples => "adaptive concurrency needs at least one recovery sample",
            Self::ExceedsLimitMaximum => {
                "adaptive concurrency maximum exceeds the attached limit maximum"
            }
            Self::Admission(error) => return write!(f, "cannot configure adaptive limit: {error}"),
        })
    }
}

impl std::error::Error for AdaptiveLimitError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_apply_one_bounded_adjustment_and_recover() {
        let limit = ConcurrencyLimit::new(20, 20).unwrap();
        let adaptive =
            AdaptiveConcurrency::new(limit.clone(), 1, 20, 12, Duration::from_millis(100), 0, 2)
                .unwrap();
        assert_eq!(adaptive.observe_window(std::iter::empty()).unwrap(), 12);
        assert_eq!(limit.capacity(), 12);

        assert_eq!(
            adaptive
                .observe_window(std::iter::repeat_n((Duration::from_millis(150), true), 100))
                .unwrap(),
            9
        );
        assert_eq!(limit.capacity(), 9);

        for _ in 0..6 {
            adaptive
                .observe_window(std::iter::repeat_n((Duration::from_millis(50), false), 100))
                .unwrap();
        }
        assert_eq!(adaptive.current(), 12);
        assert_eq!(limit.capacity(), 12);
    }

    #[test]
    fn resizing_below_active_use_does_not_revoke_permits() {
        let limit = ConcurrencyLimit::new(8, 2).unwrap();
        let held = limit.try_acquire(6).unwrap();
        let adaptive =
            AdaptiveConcurrency::new(limit.clone(), 1, 8, 4, Duration::from_millis(10), 0, 1)
                .unwrap();
        assert_eq!(limit.available(), 0);
        assert!(matches!(
            limit.try_acquire(1),
            Err(AdmissionError::Overloaded)
        ));
        drop(held);
        assert_eq!(limit.available(), 4);
        adaptive
            .observe_window([(Duration::from_millis(50), true)])
            .unwrap();
        assert_eq!(limit.capacity(), 3);
        assert_eq!(limit.available(), 3);
    }

    #[test]
    fn invalid_bounds_and_capacity_growth_are_rejected() {
        let limit = ConcurrencyLimit::new(8, 0).unwrap();
        assert_eq!(
            AdaptiveConcurrency::new(limit.clone(), 1, 9, 4, Duration::from_millis(10), 0, 1).err(),
            Some(AdaptiveLimitError::ExceedsLimitMaximum)
        );
        assert_eq!(
            limit.set_capacity(9),
            Err(AdmissionError::ExceedsMaximumCapacity)
        );
        assert_eq!(limit.set_capacity(0), Err(AdmissionError::ZeroCapacity));
    }

    #[test]
    fn concurrent_feedback_keeps_the_shared_limit_at_the_latest_target() {
        let limit = ConcurrencyLimit::new(16, 16).unwrap();
        let adaptive =
            AdaptiveConcurrency::new(limit.clone(), 1, 16, 8, Duration::from_millis(100), 0, 1)
                .unwrap();

        std::thread::scope(|scope| {
            for worker in 0..4 {
                let adaptive = adaptive.clone();
                scope.spawn(move || {
                    for sample in 0..1_000 {
                        let overloaded = (worker + sample) % 2 == 0;
                        let latency = if overloaded {
                            Duration::from_millis(200)
                        } else {
                            Duration::from_millis(20)
                        };
                        adaptive.observe(latency, overloaded).unwrap();
                    }
                });
            }
        });

        assert_eq!(limit.capacity(), adaptive.current());
        assert!((1..=16).contains(&adaptive.current()));
    }
}
