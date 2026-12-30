use crate::{AdmissionError, ConcurrencyLimit, Permit};
use std::{
    cmp::Ordering,
    collections::VecDeque,
    fmt,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    task::{Context, Poll, Waker},
    time::Instant,
};

const SCHEDULE: [Priority; 6] = [
    Priority::High,
    Priority::High,
    Priority::High,
    Priority::Normal,
    Priority::Normal,
    Priority::Low,
];
const MAX_DEADLINE_OVERTAKES: usize = 5;

/// Service class used by [`PriorityConcurrencyLimit`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Priority {
    /// Receives three of every six scheduling turns while continuously queued.
    High,
    /// Receives two of every six scheduling turns while continuously queued.
    Normal,
    /// Receives one of every six scheduling turns while continuously queued.
    Low,
}

impl Priority {
    fn index(self) -> usize {
        match self {
            Self::High => 0,
            Self::Normal => 1,
            Self::Low => 2,
        }
    }
}

struct Waiter {
    id: Arc<()>,
    priority: Priority,
    deadline: Option<Instant>,
    weight: usize,
    waker: Option<Waker>,
}

struct State {
    closed: bool,
    cursor: usize,
    deadline_grants: [usize; 3],
    waiters: VecDeque<Waiter>,
}

impl State {
    fn next_ready(&self, available: usize) -> Option<(usize, usize, bool)> {
        for offset in 0..SCHEDULE.len() {
            let slot = (self.cursor + offset) % SCHEDULE.len();
            let priority = SCHEDULE[slot];
            let candidates =
                self.waiters.iter().enumerate().filter(|(_, waiter)| {
                    waiter.priority == priority && waiter.weight <= available
                });
            let promoted = self.deadline_grants[priority.index()] >= MAX_DEADLINE_OVERTAKES;
            let selected = if promoted {
                candidates.min_by_key(|(index, _)| *index)
            } else {
                candidates.min_by(|(left_index, left), (right_index, right)| {
                    compare_deadline(left.deadline, right.deadline)
                        .then_with(|| left_index.cmp(right_index))
                })
            };
            if let Some((index, _)) = selected {
                return Some((index, slot, promoted));
            }
        }
        None
    }

    fn take_next_waker(&mut self, available: usize) -> Option<Waker> {
        let (index, _, _) = self.next_ready(available)?;
        self.waiters[index].waker.take()
    }
}

fn compare_deadline(left: Option<Instant>, right: Option<Instant>) -> Ordering {
    match (left, right) {
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

struct Inner {
    limit: ConcurrencyLimit,
    max_waiters: usize,
    reserved_waiters: [usize; 3],
    state: Mutex<State>,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn can_enqueue(&self, state: &State, priority: Priority) -> bool {
        let length = state.waiters.len();
        if length >= self.max_waiters {
            return false;
        }
        let mut queued_by_priority = [0usize; 3];
        for waiter in &state.waiters {
            queued_by_priority[waiter.priority.index()] += 1;
        }
        let headroom_needed = self
            .reserved_waiters
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != priority.index())
            .map(|(index, reserved)| reserved.saturating_sub(queued_by_priority[index]))
            .sum::<usize>();
        self.max_waiters - length > headroom_needed
    }

    fn wake_next(&self) {
        let wake = {
            let mut state = self.lock();
            if state.closed {
                None
            } else {
                let available = self.limit.available();
                state.take_next_waker(available)
            }
        };
        if let Some(waker) = wake {
            crate::wake::wake_all([waker]);
        }
    }
}

/// A bounded weighted-priority concurrency limit with deadline order per class.
///
/// Scheduling uses a repeating high/normal/low ratio of 3:2:1. Within each
/// class, earlier supplied deadlines go first and equal or absent deadlines
/// retain FIFO order. After five deadline-ordered grants within a class, that
/// class's next turn promotes its oldest eligible waiter. This bounds deadline
/// overtaking while preserving the class schedule. A blocked weighted request
/// does not prevent another eligible request from using capacity. Optional
/// reserved waiter headroom prevents one class from occupying every queue
/// slot. Dropping a queued acquisition removes it; callers enforce context
/// cancellation and deadlines by dropping this future when their controls
/// finish.
#[derive(Clone)]
pub struct PriorityConcurrencyLimit {
    inner: Arc<Inner>,
}

impl fmt::Debug for PriorityConcurrencyLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = self.inner.lock();
        f.debug_struct("PriorityConcurrencyLimit")
            .field("capacity", &self.inner.limit.capacity())
            .field("available", &self.inner.limit.available())
            .field("max_waiters", &self.inner.max_waiters)
            .field("queued", &state.waiters.len())
            .field("closed", &state.closed)
            .finish()
    }
}

impl PriorityConcurrencyLimit {
    /// Create a limit with a shared bounded waiter queue and no reservations.
    pub fn new(capacity: usize, max_waiters: usize) -> Result<Self, AdmissionError> {
        Self::with_reservations(capacity, max_waiters, [0; 3])
    }

    /// Create a limit with per-class waiter headroom reservations.
    ///
    /// Reservations count queue slots, not active permits. The sum may not
    /// exceed `max_waiters`; unused slots remain shared by all classes.
    pub fn with_reservations(
        capacity: usize,
        max_waiters: usize,
        reserved_waiters: [usize; 3],
    ) -> Result<Self, AdmissionError> {
        let reserved = reserved_waiters
            .iter()
            .try_fold(0usize, |sum, value| sum.checked_add(*value))
            .ok_or(AdmissionError::InvalidReservations)?;
        if reserved > max_waiters {
            return Err(AdmissionError::InvalidReservations);
        }
        Ok(Self {
            inner: Arc::new(Inner {
                limit: ConcurrencyLimit::new(capacity, 0)?,
                max_waiters,
                reserved_waiters,
                state: Mutex::new(State {
                    closed: false,
                    cursor: 0,
                    deadline_grants: [0; 3],
                    waiters: VecDeque::new(),
                }),
            }),
        })
    }

    /// Current shared capacity.
    pub fn capacity(&self) -> usize {
        self.inner.limit.capacity()
    }

    /// Current unreserved capacity. This is a snapshot, not a reservation.
    pub fn available(&self) -> usize {
        self.inner.limit.available()
    }

    /// Number of registered waiters across all priority classes.
    pub fn queued(&self) -> usize {
        self.inner.lock().waiters.len()
    }

    /// Reserve immediately or reject when capacity is unavailable or waiters exist.
    pub fn try_acquire(
        &self,
        priority: Priority,
        weight: usize,
    ) -> Result<PriorityPermit, AdmissionError> {
        let state = self.inner.lock();
        if state.closed {
            return Err(AdmissionError::Closed);
        }
        if !state.waiters.is_empty() {
            return Err(AdmissionError::Overloaded);
        }
        let permit = self.inner.limit.try_acquire(weight)?;
        drop(state);
        Ok(PriorityPermit {
            inner: self.inner.clone(),
            priority,
            permit: Some(permit),
        })
    }

    /// Wait for capacity under the weighted priority and deadline schedule.
    ///
    /// A deadline only affects ordering. Pair this future with a context timer
    /// and drop it when that deadline or cancellation fires.
    pub fn acquire(
        &self,
        priority: Priority,
        weight: usize,
        deadline: Option<Instant>,
    ) -> PriorityAcquire {
        PriorityAcquire {
            inner: self.inner.clone(),
            priority,
            weight,
            deadline,
            waiter: None,
            finished: false,
        }
    }

    /// Stop admissions and wake every queued waiter with `Closed`.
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

/// A future that waits for a weighted priority permit.
pub struct PriorityAcquire {
    inner: Arc<Inner>,
    priority: Priority,
    weight: usize,
    deadline: Option<Instant>,
    waiter: Option<Arc<()>>,
    finished: bool,
}

impl Future for PriorityAcquire {
    type Output = Result<PriorityPermit, AdmissionError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        assert!(
            !this.finished,
            "priority acquisition polled after completion"
        );
        if this.weight == 0 {
            this.finished = true;
            return Poll::Ready(Err(AdmissionError::ZeroWeight));
        }

        let mut incoming_waker = Some(cx.waker().clone());
        let mut removed = None;
        let (outcome, wake_next) =
            {
                let mut state = this.inner.lock();
                if state.closed {
                    this.waiter = None;
                    this.finished = true;
                    (Poll::Ready(Err(AdmissionError::Closed)), false)
                } else if this.weight > this.inner.limit.capacity() {
                    this.finished = true;
                    (Poll::Ready(Err(AdmissionError::ExceedsCapacity)), false)
                } else if let Some(id) = &this.waiter {
                    let position = state
                        .waiters
                        .iter()
                        .position(|waiter| Arc::ptr_eq(&waiter.id, id))
                        .expect("registered priority waiter missing");
                    let available = this.inner.limit.available();
                    if let Some((_, slot, promoted)) = state
                        .next_ready(available)
                        .filter(|(selected, _, _)| *selected == position)
                    {
                        removed = state.waiters.remove(position);
                        state.cursor = (slot + 1) % SCHEDULE.len();
                        let class = this.priority.index();
                        if promoted {
                            state.deadline_grants[class] = 0;
                        } else {
                            state.deadline_grants[class] =
                                state.deadline_grants[class].saturating_add(1);
                        }
                        this.waiter = None;
                        this.finished = true;
                        let result = this.inner.limit.try_acquire(this.weight).map(|permit| {
                            PriorityPermit {
                                inner: this.inner.clone(),
                                priority: this.priority,
                                permit: Some(permit),
                            }
                        });
                        (Poll::Ready(result), true)
                    } else {
                        let waker = &mut state.waiters[position].waker;
                        if waker.as_ref().is_none_or(|old| !old.will_wake(cx.waker())) {
                            incoming_waker = waker.replace(incoming_waker.take().unwrap());
                        } else {
                            incoming_waker = None;
                        }
                        (Poll::Pending, false)
                    }
                } else if state.waiters.is_empty() {
                    match this.inner.limit.try_acquire(this.weight) {
                        Ok(permit) => {
                            this.finished = true;
                            (
                                Poll::Ready(Ok(PriorityPermit {
                                    inner: this.inner.clone(),
                                    priority: this.priority,
                                    permit: Some(permit),
                                })),
                                false,
                            )
                        }
                        Err(AdmissionError::Overloaded) => {
                            if !this.inner.can_enqueue(&state, this.priority) {
                                this.finished = true;
                                (Poll::Ready(Err(AdmissionError::Overloaded)), false)
                            } else {
                                let id = Arc::new(());
                                state.waiters.push_back(Waiter {
                                    id: id.clone(),
                                    priority: this.priority,
                                    deadline: this.deadline,
                                    weight: this.weight,
                                    waker: incoming_waker.take(),
                                });
                                this.waiter = Some(id);
                                (Poll::Pending, true)
                            }
                        }
                        Err(error) => {
                            this.finished = true;
                            (Poll::Ready(Err(error)), false)
                        }
                    }
                } else if !this.inner.can_enqueue(&state, this.priority) {
                    this.finished = true;
                    (Poll::Ready(Err(AdmissionError::Overloaded)), false)
                } else {
                    let id = Arc::new(());
                    state.waiters.push_back(Waiter {
                        id: id.clone(),
                        priority: this.priority,
                        deadline: this.deadline,
                        weight: this.weight,
                        waker: incoming_waker.take(),
                    });
                    this.waiter = Some(id);
                    (Poll::Pending, true)
                }
            };
        drop(removed);
        drop(incoming_waker);
        if wake_next {
            this.inner.wake_next();
        }
        outcome
    }
}

impl Drop for PriorityAcquire {
    fn drop(&mut self) {
        let Some(id) = self.waiter.take() else {
            return;
        };
        let removed = {
            let mut state = self.inner.lock();
            state
                .waiters
                .iter()
                .position(|waiter| Arc::ptr_eq(&waiter.id, &id))
                .and_then(|position| state.waiters.remove(position))
        };
        drop(removed);
        self.inner.wake_next();
    }
}

/// An owned reservation issued by a [`PriorityConcurrencyLimit`].
pub struct PriorityPermit {
    inner: Arc<Inner>,
    priority: Priority,
    permit: Option<Permit>,
}

impl PriorityPermit {
    /// Priority class that received this permit.
    pub fn priority(&self) -> Priority {
        self.priority
    }

    /// Capacity reserved by this permit.
    pub fn weight(&self) -> usize {
        self.permit
            .as_ref()
            .expect("permit already released")
            .weight()
    }

    /// Hold the reservation until `future` completes, panics, or is dropped.
    pub async fn scope<F: Future>(self, future: F) -> F::Output {
        let _permit = self;
        future.await
    }

    /// Retain the reservation until an HTTP body ends, errors, or is dropped.
    #[cfg(feature = "http-body")]
    pub fn hold_body<B: http_body::Body>(self, body: B) -> crate::PermitBody<B, Self> {
        crate::PermitBody::new(body, self)
    }
}

impl fmt::Debug for PriorityPermit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PriorityPermit")
            .field("priority", &self.priority)
            .field("weight", &self.weight())
            .finish()
    }
}

impl Drop for PriorityPermit {
    fn drop(&mut self) {
        drop(self.permit.take());
        self.inner.wake_next();
    }
}
