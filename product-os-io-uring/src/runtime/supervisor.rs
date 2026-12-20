//! Coordinate accept workers so a later failure cannot be hidden by an earlier join.

use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use product_os_log_trace::LogTrace;
use tokio::sync::watch;

use crate::error::{Error, Result};

enum Signal {
    Worker(usize),
    Shutdown,
}

/// A cloneable handle for requesting that an accept server stop.
#[derive(Clone)]
pub struct ShutdownHandle {
    sender: mpsc::Sender<Signal>,
}

impl ShutdownHandle {
    /// Request shutdown. Returns false if the server has already released the receiver.
    pub fn request_shutdown(&self) -> bool {
        self.sender.send(Signal::Shutdown).is_ok()
    }
}

/// A one-use shutdown receiver for [`AcceptServer::run_with_shutdown`](crate::AcceptServer::run_with_shutdown).
pub struct ShutdownReceiver {
    sender: mpsc::Sender<Signal>,
    receiver: mpsc::Receiver<Signal>,
}

/// Create a shutdown handle and its one-use receiver.
pub fn shutdown_channel() -> (ShutdownHandle, ShutdownReceiver) {
    let (sender, receiver) = mpsc::channel();
    (
        ShutdownHandle {
            sender: sender.clone(),
        },
        ShutdownReceiver { sender, receiver },
    )
}

struct Completion {
    index: usize,
    sender: mpsc::Sender<Signal>,
}

impl Drop for Completion {
    fn drop(&mut self) {
        let _ = self.sender.send(Signal::Worker(self.index));
    }
}

pub(super) struct Supervisor {
    backend: &'static str,
    trace: LogTrace,
    stop: watch::Sender<bool>,
    finished: mpsc::Sender<Signal>,
    completions: mpsc::Receiver<Signal>,
    workers: Vec<(usize, JoinHandle<Result<()>>)>,
}

impl Supervisor {
    pub(super) fn new(
        backend: &'static str,
        trace: LogTrace,
        capacity: usize,
        shutdown: Option<ShutdownReceiver>,
    ) -> Self {
        let (stop, _) = watch::channel(false);
        let ShutdownReceiver {
            sender: finished,
            receiver: completions,
        } = shutdown.unwrap_or_else(|| shutdown_channel().1);
        Self {
            backend,
            trace,
            stop,
            finished,
            completions,
            workers: Vec::with_capacity(capacity),
        }
    }

    pub(super) fn spawn(
        &mut self,
        index: usize,
        name: String,
        run: impl FnOnce(watch::Receiver<bool>) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        let stop = self.stop.subscribe();
        let completion = Completion {
            index,
            sender: self.finished.clone(),
        };
        match thread::Builder::new().name(name).spawn(move || {
            let _completion = completion;
            run(stop)
        }) {
            Ok(worker) => {
                self.workers.push((index, worker));
                Ok(())
            }
            Err(error) => {
                crate::events::emit_worker_failed(
                    &self.trace,
                    self.backend,
                    "worker_spawn",
                    crate::events::io_reason(&error),
                );
                let _ = self.stop_and_join(None);
                Err(Error::Io(error))
            }
        }
    }

    pub(super) fn wait(mut self) -> Result<()> {
        // A completion is also sent while unwinding from a worker panic.
        let first = match self.completions.recv() {
            Ok(Signal::Worker(index)) => Some(index),
            Ok(Signal::Shutdown) => {
                crate::events::emit_shutdown(&self.trace, self.backend, false);
                None
            }
            Err(_) => None,
        };
        let result = self.stop_and_join(first);
        if first.is_none() && result.is_ok() {
            crate::events::emit_shutdown(&self.trace, self.backend, true);
        }
        result
    }

    fn stop_and_join(&mut self, first: Option<usize>) -> Result<()> {
        let _ = self.stop.send(true);
        let mut primary = None;
        let mut secondary = None;
        for (index, worker) in self.workers.drain(..) {
            let result = match worker.join() {
                Ok(result) => result,
                Err(_) => {
                    crate::events::emit_worker_failed(
                        &self.trace,
                        self.backend,
                        "worker_join",
                        "worker_panicked",
                    );
                    Err(Error::WorkerPanic)
                }
            };
            if first == Some(index) {
                primary = Some(result);
            } else if result.is_err() && secondary.is_none() {
                secondary = Some(result);
            }
        }
        primary.unwrap_or_else(|| secondary.unwrap_or(Ok(())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use product_os_log_trace::{EmitError, Event, EventHook, FieldValue};

    #[derive(Default)]
    struct Capture(std::sync::Mutex<Vec<String>>);

    impl EventHook for Capture {
        fn emit(&self, event: &Event<'_>) -> std::result::Result<(), EmitError> {
            event.validate().unwrap();
            let fields = event
                .fields
                .iter()
                .filter_map(|field| match field.value {
                    FieldValue::Code(value) => Some(value.to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ");
            self.0.lock().unwrap().push(fields);
            Ok(())
        }
    }

    fn wait_for_stop(mut stop: watch::Receiver<bool>) -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async move {
                let _ = stop.changed().await;
            });
        Ok(())
    }

    #[test]
    fn later_failure_stops_and_joins_earlier_worker() {
        let mut supervisor = Supervisor::new("portable", LogTrace::default(), 2, None);
        supervisor
            .spawn(0, "waiting".into(), wait_for_stop)
            .unwrap();
        supervisor
            .spawn(1, "failed".into(), |_| {
                Err(Error::Io(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "private",
                )))
            })
            .unwrap();
        assert!(
            matches!(supervisor.wait(), Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::PermissionDenied)
        );
    }

    #[test]
    fn worker_panic_stops_siblings_and_is_reported() {
        let capture = Box::leak(Box::new(Capture::default()));
        let mut supervisor = Supervisor::new("portable", LogTrace::from_static(capture), 2, None);
        supervisor
            .spawn(0, "waiting".into(), wait_for_stop)
            .unwrap();
        supervisor
            .spawn(1, "panicking".into(), |_| panic!("private panic"))
            .unwrap();
        assert!(matches!(supervisor.wait(), Err(Error::WorkerPanic)));
        let events = capture.0.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert!(events[0].contains("worker_panicked"));
        assert!(!events[0].contains("private panic"));
    }
}
