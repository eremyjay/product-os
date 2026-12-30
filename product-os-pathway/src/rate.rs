use std::{
    fmt,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

const NANOS_PER_SECOND: u128 = 1_000_000_000;

fn duration_from_nanos(nanos: u128) -> Option<Duration> {
    let seconds = u64::try_from(nanos / NANOS_PER_SECOND).ok()?;
    Some(Duration::new(seconds, (nanos % NANOS_PER_SECOND) as u32))
}

fn validate_cost(cost: u64, capacity: u64) -> Result<(), RateError> {
    if cost == 0 {
        Err(RateError::ZeroCost)
    } else if cost > capacity {
        Err(RateError::CostExceedsCapacity)
    } else {
        Ok(())
    }
}

/// Result of a non-blocking rate admission attempt.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RateOutcome {
    /// The requested cost was deducted. `remaining` counts whole units.
    Granted { remaining: u64 },
    /// No units were deducted. `None` means the wait exceeds `Duration`'s range.
    Limited { retry_after: Option<Duration> },
}

/// Invalid configuration, request, or supplied clock value.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RateError {
    /// Capacity must be nonzero.
    ZeroCapacity,
    /// Interval must be nonzero.
    ZeroInterval,
    /// Token refill amount must be nonzero.
    ZeroRefill,
    /// Request cost must be nonzero.
    ZeroCost,
    /// Request cost exceeds the maximum possible capacity.
    CostExceedsCapacity,
    /// A supplied instant precedes the last accepted clock observation.
    ClockMovedBackwards,
    /// The chosen capacity and interval cannot be represented precisely.
    ConfigurationOverflow,
}

impl fmt::Display for RateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ZeroCapacity => "rate capacity must be positive",
            Self::ZeroInterval => "rate interval must be positive",
            Self::ZeroRefill => "token refill must be positive",
            Self::ZeroCost => "request cost must be positive",
            Self::CostExceedsCapacity => "request cost exceeds rate capacity",
            Self::ClockMovedBackwards => "rate clock moved backwards",
            Self::ConfigurationOverflow => "rate configuration exceeds arithmetic bounds",
        })
    }
}
impl std::error::Error for RateError {}

struct WindowState {
    origin: Instant,
    last: Instant,
    index: u128,
    used: u64,
}
struct WindowInner {
    capacity: u64,
    period: Duration,
    state: Mutex<WindowState>,
}

/// A shared fixed-window rate limit aligned to its creation instant.
///
/// A full window's allowance can be consumed immediately before and after a
/// boundary. Clones share one window. This limiter rejects excess work; it does
/// not queue or sleep.
#[derive(Clone)]
pub struct FixedWindow {
    inner: Arc<WindowInner>,
}

impl FixedWindow {
    /// Create a limit using the current monotonic clock.
    pub fn new(capacity: u64, period: Duration) -> Result<Self, RateError> {
        Self::new_at(capacity, period, Instant::now())
    }

    /// Create a limit anchored at an explicitly supplied monotonic instant.
    pub fn new_at(capacity: u64, period: Duration, now: Instant) -> Result<Self, RateError> {
        if capacity == 0 {
            return Err(RateError::ZeroCapacity);
        }
        if period.is_zero() {
            return Err(RateError::ZeroInterval);
        }
        Ok(Self {
            inner: Arc::new(WindowInner {
                capacity,
                period,
                state: Mutex::new(WindowState {
                    origin: now,
                    last: now,
                    index: 0,
                    used: 0,
                }),
            }),
        })
    }

    fn lock(&self) -> MutexGuard<'_, WindowState> {
        self.inner.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Attempt to deduct `cost` at the current monotonic instant.
    pub fn try_acquire(&self, cost: u64) -> Result<RateOutcome, RateError> {
        validate_cost(cost, self.inner.capacity)?;
        let mut state = self.lock();
        self.acquire_locked(&mut state, cost, Instant::now())
    }

    /// Attempt to deduct `cost` at `now`; useful for deterministic clocks.
    /// Instants must be nondecreasing across all clones.
    pub fn try_acquire_at(&self, cost: u64, now: Instant) -> Result<RateOutcome, RateError> {
        validate_cost(cost, self.inner.capacity)?;
        self.acquire_locked(&mut self.lock(), cost, now)
    }

    fn acquire_locked(
        &self,
        state: &mut WindowState,
        cost: u64,
        now: Instant,
    ) -> Result<RateOutcome, RateError> {
        if now < state.last {
            return Err(RateError::ClockMovedBackwards);
        }
        let elapsed = now.duration_since(state.origin).as_nanos();
        let period = self.inner.period.as_nanos();
        let index = elapsed / period;
        if index != state.index {
            state.index = index;
            state.used = 0;
        }
        state.last = now;
        if cost <= self.inner.capacity - state.used {
            state.used += cost;
            Ok(RateOutcome::Granted {
                remaining: self.inner.capacity - state.used,
            })
        } else {
            Ok(RateOutcome::Limited {
                retry_after: duration_from_nanos(period - elapsed % period),
            })
        }
    }
}

impl fmt::Debug for FixedWindow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FixedWindow")
            .field("capacity", &self.inner.capacity)
            .field("period", &self.inner.period)
            .finish_non_exhaustive()
    }
}

struct BucketState {
    last: Instant,
    credits: u128,
}
struct BucketInner {
    capacity: u64,
    interval_nanos: u128,
    refill: u64,
    max_credits: u128,
    state: Mutex<BucketState>,
}

/// A shared token bucket with exact fractional refill and bounded burst capacity.
///
/// Starts full and refills `refill` units per `interval`. Clones share state.
/// No floating-point arithmetic, sleeping, or queueing is used. To preserve
/// exact arithmetic, configurations where capacity times interval nanoseconds
/// exceeds `u128::MAX` are rejected.
#[derive(Clone)]
pub struct TokenBucket {
    inner: Arc<BucketInner>,
}

impl TokenBucket {
    /// Create a full bucket using the current monotonic clock.
    pub fn new(capacity: u64, refill: u64, interval: Duration) -> Result<Self, RateError> {
        Self::new_at(capacity, refill, interval, Instant::now())
    }

    /// Create a full bucket using an explicitly supplied starting instant.
    pub fn new_at(
        capacity: u64,
        refill: u64,
        interval: Duration,
        now: Instant,
    ) -> Result<Self, RateError> {
        if capacity == 0 {
            return Err(RateError::ZeroCapacity);
        }
        if refill == 0 {
            return Err(RateError::ZeroRefill);
        }
        if interval.is_zero() {
            return Err(RateError::ZeroInterval);
        }
        let interval_nanos = interval.as_nanos();
        let max_credits = interval_nanos
            .checked_mul(u128::from(capacity))
            .ok_or(RateError::ConfigurationOverflow)?;
        Ok(Self {
            inner: Arc::new(BucketInner {
                capacity,
                interval_nanos,
                refill,
                max_credits,
                state: Mutex::new(BucketState {
                    last: now,
                    credits: max_credits,
                }),
            }),
        })
    }

    fn lock(&self) -> MutexGuard<'_, BucketState> {
        self.inner.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Attempt to deduct `cost` at the current monotonic instant.
    pub fn try_acquire(&self, cost: u64) -> Result<RateOutcome, RateError> {
        validate_cost(cost, self.inner.capacity)?;
        let mut state = self.lock();
        self.acquire_locked(&mut state, cost, Instant::now())
    }

    /// Attempt to deduct `cost` at `now`; instants must be nondecreasing across clones.
    pub fn try_acquire_at(&self, cost: u64, now: Instant) -> Result<RateOutcome, RateError> {
        validate_cost(cost, self.inner.capacity)?;
        self.acquire_locked(&mut self.lock(), cost, now)
    }

    fn acquire_locked(
        &self,
        state: &mut BucketState,
        cost: u64,
        now: Instant,
    ) -> Result<RateOutcome, RateError> {
        let elapsed = now
            .checked_duration_since(state.last)
            .ok_or(RateError::ClockMovedBackwards)?
            .as_nanos();
        let refill = elapsed.saturating_mul(u128::from(self.inner.refill));
        state.credits = state
            .credits
            .saturating_add(refill)
            .min(self.inner.max_credits);
        state.last = now;
        let required = u128::from(cost) * self.inner.interval_nanos;
        if state.credits >= required {
            state.credits -= required;
            Ok(RateOutcome::Granted {
                remaining: (state.credits / self.inner.interval_nanos) as u64,
            })
        } else {
            let missing = required - state.credits;
            let rate = u128::from(self.inner.refill);
            let wait_nanos = missing.div_ceil(rate);
            Ok(RateOutcome::Limited {
                retry_after: duration_from_nanos(wait_nanos),
            })
        }
    }
}

impl fmt::Debug for TokenBucket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenBucket")
            .field("capacity", &self.inner.capacity)
            .field("refill", &self.inner.refill)
            .field("interval_nanos", &self.inner.interval_nanos)
            .finish_non_exhaustive()
    }
}
