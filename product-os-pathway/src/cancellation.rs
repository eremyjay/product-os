use std::{
    collections::HashMap,
    fmt,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, MutexGuard},
    task::{Context, Poll, Waker},
};

#[derive(Default)]
struct State {
    cancelled: bool,
    next_id: u64,
    waiters: HashMap<u64, Waker>,
}

/// A cloneable cooperative cancellation scope.
///
/// Clones refer to the same scope. Calling [`cancel`](Self::cancel) wakes all
/// current waiters, and a dropped waiter removes its registration. Cancellation
/// does not forcibly stop work that does not observe the token. Each polled
/// pending waiter registers a waker; callers are responsible for bounding the
/// number of concurrent waiters on a token.
#[derive(Clone, Default)]
pub struct CancellationToken {
    state: Arc<Mutex<State>>,
}

impl fmt::Debug for CancellationToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CancellationToken")
            .field("cancelled", &self.is_cancelled())
            .finish()
    }
}

impl CancellationToken {
    /// Create an uncancelled scope.
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Cancel this scope and wake registered waiters. This operation is idempotent.
    /// If a waker unwinds, the remaining wakeups are attempted before the first
    /// panic is resumed. This guarantee applies when unwinding is enabled.
    pub fn cancel(&self) {
        let waiters = {
            let mut state = self.lock();
            if state.cancelled {
                return;
            }
            state.cancelled = true;
            std::mem::take(&mut state.waiters)
        };
        crate::wake::wake_all(waiters.into_values());
    }

    /// Return whether this scope has been cancelled.
    pub fn is_cancelled(&self) -> bool {
        self.lock().cancelled
    }

    /// Wait until this scope is cancelled.
    pub fn cancelled(&self) -> Cancelled<'_> {
        Cancelled {
            token: self,
            id: None,
        }
    }
}

/// Future returned by [`CancellationToken::cancelled`].
pub struct Cancelled<'a> {
    token: &'a CancellationToken,
    id: Option<u64>,
}

impl Future for Cancelled<'_> {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let token = self.token;
        let mut incoming_waker = Some(cx.waker().clone());
        let mut state = token.lock();
        if state.cancelled {
            self.id = None;
            return Poll::Ready(());
        }
        let id = match self.id {
            Some(id) => id,
            None => {
                let id = state.next_id;
                state.next_id = state
                    .next_id
                    .checked_add(1)
                    .expect("cancellation waiter id exhausted");
                self.id = Some(id);
                id
            }
        };
        let replaced = match state.waiters.get_mut(&id) {
            Some(waker) if !waker.will_wake(cx.waker()) => Some(std::mem::replace(
                waker,
                incoming_waker.take().expect("waker present"),
            )),
            Some(_) => None,
            None => {
                state
                    .waiters
                    .insert(id, incoming_waker.take().expect("waker present"));
                None
            }
        };
        drop(state);
        drop(replaced);
        drop(incoming_waker);
        Poll::Pending
    }
}

impl Drop for Cancelled<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            let removed = { self.token.lock().waiters.remove(&id) };
            drop(removed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropped_waiters_are_removed() {
        let token = CancellationToken::new();
        let mut future = Box::pin(token.cancelled());
        let mut cx = Context::from_waker(Waker::noop());
        assert!(future.as_mut().poll(&mut cx).is_pending());
        assert_eq!(token.lock().waiters.len(), 1);
        drop(future);
        assert!(token.lock().waiters.is_empty());
    }
}
