use std::{
    fmt,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

struct Inner {
    failure_threshold: usize,
    cooldown: Duration,
    probe_limit: usize,
    recovery_successes: usize,
    state: Mutex<State>,
}
struct State {
    epoch: Arc<()>,
    phase: Phase,
}
enum Phase {
    Closed { failures: usize },
    Open { since: Instant },
    HalfOpen { active: usize, successes: usize },
}
impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}
impl State {
    fn transition(&mut self, phase: Phase) {
        self.epoch = Arc::new(());
        self.phase = phase;
    }
}

/// A shared, non-queuing circuit breaker based on consecutive failures.
///
/// Each admitted call owns a [`BreakerPermit`]. Report its result explicitly;
/// dropping it without a result is neutral and releases a half-open probe slot.
/// Results from an earlier breaker state cannot change a later state. Times
/// passed to `_at` methods must come from the same monotonic clock.
#[derive(Clone)]
pub struct CircuitBreaker {
    inner: Arc<Inner>,
}

impl CircuitBreaker {
    /// Create a breaker with positive failure, probe and recovery thresholds.
    /// The recovery threshold counts successful half-open probes; it may exceed
    /// the number of concurrent probes. A zero cooldown permits an immediate
    /// half-open transition on the next admission.
    pub fn new(
        failure_threshold: usize,
        cooldown: Duration,
        probe_limit: usize,
        recovery_successes: usize,
    ) -> Result<Self, BreakerConfigError> {
        if failure_threshold == 0 || probe_limit == 0 || recovery_successes == 0 {
            return Err(BreakerConfigError);
        }
        Ok(Self {
            inner: Arc::new(Inner {
                failure_threshold,
                cooldown,
                probe_limit,
                recovery_successes,
                state: Mutex::new(State {
                    epoch: Arc::new(()),
                    phase: Phase::Closed { failures: 0 },
                }),
            }),
        })
    }

    /// Attempt admission using the current monotonic time.
    pub fn try_acquire(&self) -> Result<BreakerPermit, BreakerRejection> {
        self.try_acquire_at(Instant::now())
    }

    /// Attempt admission without waiting. Cooldown is measured from the failure
    /// that opened the breaker; an earlier supplied time does not shorten it.
    pub fn try_acquire_at(&self, now: Instant) -> Result<BreakerPermit, BreakerRejection> {
        let mut state = self.inner.lock();
        if let Phase::Open { since } = state.phase {
            let elapsed = now.checked_duration_since(since).unwrap_or_default();
            if elapsed < self.inner.cooldown {
                return Err(BreakerRejection::Open {
                    retry_after: self.inner.cooldown - elapsed,
                });
            }
            state.transition(Phase::HalfOpen {
                active: 0,
                successes: 0,
            });
        }
        let probe = match &mut state.phase {
            Phase::Closed { .. } => false,
            Phase::HalfOpen { active, .. } => {
                if *active >= self.inner.probe_limit {
                    return Err(BreakerRejection::ProbeLimit);
                }
                *active += 1;
                true
            }
            Phase::Open { .. } => unreachable!(),
        };
        Ok(BreakerPermit {
            inner: self.inner.clone(),
            epoch: state.epoch.clone(),
            probe,
            finished: false,
        })
    }

    /// Return the current state without advancing its cooldown.
    pub fn state(&self) -> BreakerState {
        match self.inner.lock().phase {
            Phase::Closed { .. } => BreakerState::Closed,
            Phase::Open { .. } => BreakerState::Open,
            Phase::HalfOpen { .. } => BreakerState::HalfOpen,
        }
    }
}
impl fmt::Debug for CircuitBreaker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CircuitBreaker")
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}

/// A breaker admission. Dropping an unfinished probe returns its slot without
/// counting it as success or failure, including on cancellation or unwind.
pub struct BreakerPermit {
    inner: Arc<Inner>,
    epoch: Arc<()>,
    probe: bool,
    finished: bool,
}
impl BreakerPermit {
    /// Report success, closing a half-open breaker after enough successful probes.
    pub fn success(mut self) {
        self.finish(true, Instant::now());
    }
    /// Report failure using the current monotonic time.
    pub fn failure(mut self) {
        self.finish(false, Instant::now());
    }
    /// Report failure with a caller-supplied monotonic time for deterministic clocks.
    pub fn failure_at(mut self, now: Instant) {
        self.finish(false, now);
    }
    fn finish(&mut self, success: bool, now: Instant) {
        let mut state = self.inner.lock();
        self.finished = true;
        if !Arc::ptr_eq(&state.epoch, &self.epoch) {
            return;
        }
        match &mut state.phase {
            Phase::Closed { failures } => {
                if success {
                    *failures = 0;
                } else {
                    *failures += 1;
                    if *failures >= self.inner.failure_threshold {
                        state.transition(Phase::Open { since: now });
                    }
                }
            }
            Phase::HalfOpen { active, successes } => {
                debug_assert!(self.probe && *active > 0);
                *active -= 1;
                if !success {
                    state.transition(Phase::Open { since: now });
                } else {
                    *successes += 1;
                    if *successes >= self.inner.recovery_successes {
                        state.transition(Phase::Closed { failures: 0 });
                    }
                }
            }
            Phase::Open { .. } => unreachable!(),
        }
    }
}
impl Drop for BreakerPermit {
    fn drop(&mut self) {
        if self.finished || !self.probe {
            return;
        }
        let mut state = self.inner.lock();
        if Arc::ptr_eq(&state.epoch, &self.epoch) {
            if let Phase::HalfOpen { active, .. } = &mut state.phase {
                *active -= 1;
            }
        }
    }
}

/// Observable circuit state. Cooldown transitions occur on admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BreakerState {
    /// Normal admission.
    Closed,
    /// Requests are rejected during cooldown.
    Open,
    /// Only a bounded number of probes are admitted.
    HalfOpen,
}
/// Invalid zero threshold or probe capacity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BreakerConfigError;
impl fmt::Display for BreakerConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("breaker thresholds and probe limit must be positive")
    }
}
impl std::error::Error for BreakerConfigError {}
/// Admission rejection from an open or probe-saturated breaker.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BreakerRejection {
    /// Cooldown has not elapsed.
    Open {
        /// Remaining cooldown at the supplied time.
        retry_after: Duration,
    },
    /// All half-open probe slots are occupied.
    ProbeLimit,
}
impl fmt::Display for BreakerRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open { .. } => f.write_str("circuit is open"),
            Self::ProbeLimit => f.write_str("circuit probe limit reached"),
        }
    }
}
impl std::error::Error for BreakerRejection {}
