use std::{
    collections::VecDeque,
    fmt,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    task::{Context, Poll, Waker},
};

struct Waiter {
    id: Arc<()>,
    weight: usize,
    waker: Option<Waker>,
}

struct State {
    capacity: usize,
    available: usize,
    in_use: usize,
    closed: bool,
    waiters: VecDeque<Waiter>,
}

impl State {
    fn take_wakeable_head(&mut self) -> Option<Waker> {
        let available = self.available;
        self.waiters
            .front_mut()
            .filter(|waiter| waiter.weight <= available)
            .and_then(|waiter| waiter.waker.take())
    }
}

struct Inner {
    capacity: usize,
    max_waiters: usize,
    state: Mutex<State>,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn validate(&self, weight: usize) -> Result<(), AdmissionError> {
        if weight == 0 {
            Err(AdmissionError::ZeroWeight)
        } else if weight > self.capacity {
            Err(AdmissionError::ExceedsCapacity)
        } else {
            Ok(())
        }
    }
}

/// A strict shared weighted concurrency limit with a bounded FIFO waiter queue.
///
/// Clones share capacity and queue state. New callers cannot bypass queued
/// waiters, so a heavy head waiter can intentionally block lighter ones.
/// Dropping an acquisition future removes its waiter. Permits are released on
/// drop; [`Permit::scope`] holds one until its wrapped future ends or is dropped.
#[derive(Clone)]
pub struct ConcurrencyLimit {
    inner: Arc<Inner>,
}

impl fmt::Debug for ConcurrencyLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.inner.lock();
        f.debug_struct("ConcurrencyLimit")
            .field("capacity", &state.capacity)
            .field("max_capacity", &self.inner.capacity)
            .field("available", &state.available)
            .field("queued", &state.waiters.len())
            .field("closed", &state.closed)
            .finish()
    }
}

impl ConcurrencyLimit {
    /// Create a limit. `max_waiters = 0` gives reject-only admission.
    pub fn new(capacity: usize, max_waiters: usize) -> Result<Self, AdmissionError> {
        if capacity == 0 {
            return Err(AdmissionError::ZeroCapacity);
        }
        Ok(Self {
            inner: Arc::new(Inner {
                capacity,
                max_waiters,
                state: Mutex::new(State {
                    capacity,
                    available: capacity,
                    in_use: 0,
                    closed: false,
                    waiters: VecDeque::new(),
                }),
            }),
        })
    }

    /// Current capacity shared by all clones.
    pub fn capacity(&self) -> usize {
        self.inner.lock().capacity
    }

    /// Largest capacity this limit may be set to.
    pub fn max_capacity(&self) -> usize {
        self.inner.capacity
    }

    /// Change the effective capacity without revoking existing permits.
    ///
    /// Reducing capacity below current use blocks new admissions until enough
    /// permits are returned. Queued waiters are woken to recheck their weight
    /// against the new capacity. Capacity may not exceed the original maximum.
    pub fn set_capacity(&self, capacity: usize) -> Result<(), AdmissionError> {
        if capacity == 0 {
            return Err(AdmissionError::ZeroCapacity);
        }
        if capacity > self.inner.capacity {
            return Err(AdmissionError::ExceedsMaximumCapacity);
        }
        let wakers = {
            let mut state = self.inner.lock();
            state.capacity = capacity;
            state.available = capacity.saturating_sub(state.in_use);
            state
                .waiters
                .iter_mut()
                .filter_map(|waiter| waiter.waker.take())
                .collect::<Vec<_>>()
        };
        crate::wake::wake_all(wakers);
        Ok(())
    }

    /// Current unreserved capacity. This is a snapshot, not a reservation.
    pub fn available(&self) -> usize {
        self.inner.lock().available
    }

    /// Current number of registered waiters.
    pub fn queued(&self) -> usize {
        self.inner.lock().waiters.len()
    }

    /// Reserve immediately or reject if capacity is unavailable or waiters exist.
    pub fn try_acquire(&self, weight: usize) -> Result<Permit, AdmissionError> {
        self.inner.validate(weight)?;
        let mut state = self.inner.lock();
        if state.closed {
            return Err(AdmissionError::Closed);
        }
        if weight > state.capacity {
            return Err(AdmissionError::ExceedsCapacity);
        }
        if !state.waiters.is_empty() || state.available < weight {
            return Err(AdmissionError::Overloaded);
        }
        state.available -= weight;
        state.in_use += weight;
        Ok(Permit {
            inner: self.inner.clone(),
            weight,
        })
    }

    /// Wait in FIFO order for capacity, or reject if the waiter queue is full.
    ///
    /// Validation and registration happen when the returned future is polled.
    pub fn acquire(&self, weight: usize) -> Acquire {
        Acquire {
            inner: self.inner.clone(),
            weight,
            waiter: None,
            finished: false,
        }
    }

    /// Stop new admissions and wake queued waiters with `Closed`.
    /// Existing permits remain valid until dropped. Closing is idempotent.
    /// If a waker unwinds, the remaining wakeups are attempted before the first
    /// panic is resumed. This guarantee applies when unwinding is enabled.
    pub fn close(&self) {
        let waiters = {
            let mut state = self.inner.lock();
            if state.closed {
                return;
            }
            state.closed = true;
            std::mem::take(&mut state.waiters)
        };
        crate::wake::wake_all(waiters.into_iter().filter_map(|waiter| waiter.waker));
    }
}

/// An owned reservation of capacity. It cannot be cloned.
pub struct Permit {
    inner: Arc<Inner>,
    weight: usize,
}

impl Permit {
    /// Capacity reserved by this permit.
    pub fn weight(&self) -> usize {
        self.weight
    }

    /// Hold this permit until `future` completes, panics, or is dropped.
    ///
    /// This scopes capacity to the wrapped future. To include streaming body
    /// consumption, wrap the body-consumption future rather than only the
    /// future that produces the response.
    pub async fn scope<F: Future>(self, future: F) -> F::Output {
        let _permit = self;
        future.await
    }

    /// Retain capacity until an HTTP body ends, errors, or is dropped.
    ///
    /// Available with the `http-body` feature. This explicitly scopes the
    /// existing permit; it does not acquire capacity or wrap responses itself.
    #[cfg(feature = "http-body")]
    pub fn hold_body<B: http_body::Body>(self, body: B) -> crate::PermitBody<B> {
        crate::PermitBody::new(body, self)
    }
}

impl fmt::Debug for Permit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Permit")
            .field("weight", &self.weight)
            .finish_non_exhaustive()
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        let wake = {
            let mut state = self.inner.lock();
            state.in_use = state
                .in_use
                .checked_sub(self.weight)
                .expect("permit use accounting underflow");
            state.available = state.capacity.saturating_sub(state.in_use);
            debug_assert!(state.available <= state.capacity);
            state.take_wakeable_head()
        };
        if let Some(waker) = wake {
            waker.wake();
        }
    }
}

/// Future that acquires a weighted permit.
pub struct Acquire {
    inner: Arc<Inner>,
    weight: usize,
    waiter: Option<Arc<()>>,
    finished: bool,
}

impl Future for Acquire {
    type Output = Result<Permit, AdmissionError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        assert!(!this.finished, "acquisition polled after completion");
        if let Err(error) = this.inner.validate(this.weight) {
            this.finished = true;
            return Poll::Ready(Err(error));
        }
        let inner = this.inner.clone();
        // Raw waker clone implementations may run arbitrary code.
        let mut incoming_waker = Some(cx.waker().clone());
        let mut removed_waiter = None;
        let mut replaced_waker = None;
        let (outcome, wake) = {
            let mut state = inner.lock();
            if state.closed {
                this.waiter = None;
                this.finished = true;
                (Poll::Ready(Err(AdmissionError::Closed)), None)
            } else if this.weight > state.capacity {
                if let Some(id) = this.waiter.take() {
                    removed_waiter = state
                        .waiters
                        .iter()
                        .position(|waiter| Arc::ptr_eq(&waiter.id, &id))
                        .and_then(|position| state.waiters.remove(position));
                }
                this.finished = true;
                let wake = state.take_wakeable_head();
                (Poll::Ready(Err(AdmissionError::ExceedsCapacity)), wake)
            } else if let Some(id) = &this.waiter {
                let position = state
                    .waiters
                    .iter()
                    .position(|waiter| Arc::ptr_eq(&waiter.id, id))
                    .expect("registered waiter missing");
                if position == 0 && state.available >= this.weight {
                    removed_waiter = state.waiters.pop_front();
                    state.available -= this.weight;
                    state.in_use += this.weight;
                    this.waiter = None;
                    this.finished = true;
                    let wake = state.take_wakeable_head();
                    (
                        Poll::Ready(Ok(Permit {
                            inner: inner.clone(),
                            weight: this.weight,
                        })),
                        wake,
                    )
                } else {
                    let waker = &mut state.waiters[position].waker;
                    if waker.as_ref().is_none_or(|old| !old.will_wake(cx.waker())) {
                        replaced_waker =
                            waker.replace(incoming_waker.take().expect("waker present"));
                    }
                    (Poll::Pending, None)
                }
            } else if state.waiters.is_empty() && state.available >= this.weight {
                state.available -= this.weight;
                state.in_use += this.weight;
                this.finished = true;
                (
                    Poll::Ready(Ok(Permit {
                        inner: inner.clone(),
                        weight: this.weight,
                    })),
                    None,
                )
            } else if state.waiters.len() >= inner.max_waiters {
                this.finished = true;
                (Poll::Ready(Err(AdmissionError::Overloaded)), None)
            } else {
                let id = Arc::new(());
                state.waiters.push_back(Waiter {
                    id: id.clone(),
                    weight: this.weight,
                    waker: incoming_waker.take(),
                });
                this.waiter = Some(id);
                (Poll::Pending, None)
            }
        };
        // Waker destructors may run user code, so release them outside the lock.
        drop(removed_waiter);
        drop(replaced_waker);
        drop(incoming_waker);
        if let Some(waker) = wake {
            waker.wake();
        }
        outcome
    }
}

impl Drop for Acquire {
    fn drop(&mut self) {
        let Some(id) = self.waiter.take() else {
            return;
        };
        let (removed, wake) = {
            let mut state = self.inner.lock();
            let removed = state
                .waiters
                .iter()
                .position(|waiter| Arc::ptr_eq(&waiter.id, &id))
                .and_then(|position| state.waiters.remove(position));
            (removed, state.take_wakeable_head())
        };
        drop(removed);
        if let Some(waker) = wake {
            waker.wake();
        }
    }
}

/// A configuration or admission failure.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmissionError {
    /// Total capacity must be positive.
    ZeroCapacity,
    /// A request's weight must be positive.
    ZeroWeight,
    /// A request cannot exceed total capacity.
    ExceedsCapacity,
    /// A resize cannot exceed the capacity configured at construction.
    ExceedsMaximumCapacity,
    /// Per-class reservations are invalid or exceed the waiter bound.
    InvalidReservations,
    /// No immediate capacity or bounded waiter slot is available.
    Overloaded,
    /// The limit has been closed.
    Closed,
}

impl fmt::Display for AdmissionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ZeroCapacity => "concurrency capacity must be positive",
            Self::ZeroWeight => "request weight must be positive",
            Self::ExceedsCapacity => "request weight exceeds capacity",
            Self::ExceedsMaximumCapacity => "capacity exceeds the configured maximum",
            Self::InvalidReservations => "priority waiter reservations exceed the queue bound",
            Self::Overloaded => "concurrency limit overloaded",
            Self::Closed => "concurrency limit closed",
        })
    }
}
impl std::error::Error for AdmissionError {}

/// How a request obtains concurrency capacity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmissionPolicy {
    /// Wait in the bounded FIFO queue, rejecting when it is full.
    Wait,
    /// Reject immediately when capacity is unavailable.
    Reject,
}
