//! Fan-out wakeups must not strand other waiters when one waker panics.
use std::{
    panic::{catch_unwind, resume_unwind, AssertUnwindSafe},
    task::Waker,
};

pub(crate) fn wake_all(wakers: impl IntoIterator<Item = Waker>) {
    let mut panics = Vec::new();
    for waker in wakers {
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| waker.wake())) {
            panics.push(payload);
        }
    }
    if !panics.is_empty() {
        let first = panics.remove(0);
        drop(panics);
        resume_unwind(first);
    }
}
