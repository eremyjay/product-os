//! Structured JSON lines and an optional bounded, host-owned writer.

use crate::tracing::{event_attributes, EventLevel, EventPolicy};
use crate::{DetailLevel, EmitError, Event, EventHook};
use serde_json::{json, Value};
use std::io::{self, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

type Resolver = dyn for<'a> Fn(&Event<'a>) -> Option<EventPolicy> + Send + Sync;

fn level_name(level: EventLevel) -> &'static str {
    match level {
        EventLevel::Error => "error",
        EventLevel::Warn => "warn",
        EventLevel::Info => "info",
        EventLevel::Debug => "debug",
        EventLevel::Trace => "trace",
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn encode(
    service: &str,
    event: &Event<'_>,
    policy: EventPolicy,
    #[cfg(feature = "masking")] masking: &crate::masking::MaskingPolicy,
) -> Result<Vec<u8>, EmitError> {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|time| time.as_micros().min(u64::MAX as u128) as u64);
    let context = event.context;
    #[allow(unused_mut)]
    let mut attributes = event_attributes(event, policy.fields);
    #[cfg(feature = "masking")]
    let attributes_report = crate::tracing::mask_attributes(masking, &mut attributes);
    #[cfg(feature = "masking")]
    let message = masking.apply("message", policy.message);
    #[cfg(feature = "masking")]
    let report = (
        attributes_report.masked || message.masked,
        attributes_report.redacted || message.redacted,
    );
    #[cfg(feature = "masking")]
    let message = message.text;
    #[cfg(not(feature = "masking"))]
    let message = policy.message;
    #[allow(unused_mut)]
    let mut record = json!({
        "timestamp_us": timestamp,
        "service": service,
        "event_code": event.descriptor.code.as_str(),
        "outcome_class": event.descriptor.outcome.as_str(),
        "level": level_name(policy.level),
        "message": message,
        "request_id": context.request_id.map(|id| hex(&id.0)),
        "trace_id": context.trace_id.map(|id| hex(&id.0)),
        "span_id": context.span_id.map(|id| hex(&id.bytes())),
        "operation_id": context.operation_id.map(|id| hex(&id.0)),
        "attributes": Value::Object(attributes),
    });
    #[cfg(feature = "masking")]
    if report.0 || report.1 {
        record["text_policy"] = json!({ "masked": report.0, "redacted": report.1 });
    }
    let mut bytes = serde_json::to_vec(&record).map_err(|_| EmitError)?;
    bytes.push(b'\n');
    Ok(bytes)
}

/// A synchronous structured writer. Approved attributes retain their JSON types.
pub struct JsonLinesHook<W: Write + Send + 'static> {
    service: &'static str,
    writer: Mutex<W>,
    resolver: Arc<Resolver>,
    detail: DetailLevel,
    #[cfg(feature = "masking")]
    masking: crate::masking::MaskingPolicy,
}

impl<W: Write + Send + 'static> JsonLinesHook<W> {
    /// Create a writer with an event-aware policy resolver.
    pub fn new<F>(service: &'static str, writer: W, resolver: F) -> Self
    where
        F: for<'a> Fn(&Event<'a>) -> Option<EventPolicy> + Send + Sync + 'static,
    {
        Self {
            service,
            writer: Mutex::new(writer),
            resolver: Arc::new(resolver),
            detail: DetailLevel::Verbose,
            #[cfg(feature = "masking")]
            masking: Default::default(),
        }
    }

    /// Apply host-configured masking before writing records.
    #[cfg(feature = "masking")]
    pub fn with_masking(mut self, masking: crate::masking::MaskingPolicy) -> Self {
        self.masking = masking;
        self
    }

    /// Set the highest requested optional detail.
    pub fn with_detail_level(mut self, detail: DetailLevel) -> Self {
        self.detail = detail;
        self
    }

    /// Flush the underlying writer.
    pub fn flush(&self) -> io::Result<()> {
        self.writer
            .lock()
            .map_err(|_| io::Error::other("writer lock poisoned"))?
            .flush()
    }
}

impl<W: Write + Send + 'static> EventHook for JsonLinesHook<W> {
    fn enabled(&self, _: &crate::EventDescriptor, detail: DetailLevel) -> bool {
        detail <= self.detail
    }
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        let policy = (self.resolver)(event).ok_or(EmitError)?;
        let bytes = encode(
            self.service,
            event,
            policy,
            #[cfg(feature = "masking")]
            &self.masking,
        )?;
        self.writer
            .lock()
            .map_err(|_| EmitError)?
            .write_all(&bytes)
            .map_err(|_| EmitError)
    }
}

/// Queue health. Counts are cumulative except for the current pending count.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct QueueSnapshot {
    /// Records waiting or being written.
    pub pending: usize,
    /// Records rejected because the queue was full or closed.
    pub dropped: usize,
    /// Records successfully written to the writer.
    pub written: usize,
    /// Writer or flush errors.
    pub writer_errors: usize,
}

#[derive(Default)]
struct QueueCounters {
    pending: AtomicUsize,
    dropped: AtomicUsize,
    written: AtomicUsize,
    writer_errors: AtomicUsize,
}

fn increment(counter: &AtomicUsize) {
    let _ = counter.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |v| {
        Some(v.saturating_add(1))
    });
}

enum Message {
    Record(Vec<u8>),
    Flush(mpsc::Sender<Result<(), EmitError>>),
    Shutdown(mpsc::Sender<Result<(), EmitError>>),
}

struct Queue {
    sender: Mutex<Option<mpsc::SyncSender<Message>>>,
    counters: QueueCounters,
}

/// Nonblocking producer hook for a bounded background JSON writer.
pub struct BufferedJsonLinesHook {
    service: &'static str,
    resolver: Arc<Resolver>,
    queue: Arc<Queue>,
    detail: DetailLevel,
    #[cfg(feature = "masking")]
    masking: crate::masking::MaskingPolicy,
}

/// Host-owned lifecycle and health handle for the buffered writer.
///
/// Flush and shutdown wait for the worker. Dropping this handle also shuts it
/// down and may wait for the writer. Keep it alive while producers are active.
pub struct JsonLinesController {
    queue: Arc<Queue>,
    worker: Option<JoinHandle<()>>,
}

impl BufferedJsonLinesHook {
    /// Start a bounded writer. A full queue rejects the record immediately.
    /// Capacity must be nonzero. The controller owns shutdown and health reporting.
    pub fn new<F>(
        service: &'static str,
        writer: impl Write + Send + 'static,
        capacity: usize,
        resolver: F,
    ) -> io::Result<(Self, JsonLinesController)>
    where
        F: for<'a> Fn(&Event<'a>) -> Option<EventPolicy> + Send + Sync + 'static,
    {
        if capacity == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "queue capacity must be nonzero",
            ));
        }
        let (sender, receiver) = mpsc::sync_channel(capacity);
        let queue = Arc::new(Queue {
            sender: Mutex::new(Some(sender)),
            counters: QueueCounters::default(),
        });
        let worker_queue = Arc::clone(&queue);
        let worker = thread::Builder::new()
            .name("product-os-log-writer".into())
            .spawn(move || {
                let mut writer = writer;
                let mut failed = false;
                while let Ok(message) = receiver.recv() {
                    match message {
                        Message::Record(bytes) => {
                            match writer.write_all(&bytes) {
                                Ok(()) => increment(&worker_queue.counters.written),
                                Err(_) => {
                                    increment(&worker_queue.counters.writer_errors);
                                    failed = true;
                                }
                            }
                            worker_queue
                                .counters
                                .pending
                                .fetch_sub(1, Ordering::Relaxed);
                        }
                        control => {
                            let (reply, shutdown) = match control {
                                Message::Flush(reply) => (reply, false),
                                Message::Shutdown(reply) => (reply, true),
                                Message::Record(_) => unreachable!(),
                            };
                            let flush_failed = writer.flush().is_err();
                            if flush_failed {
                                increment(&worker_queue.counters.writer_errors);
                            }
                            let _ = reply.send(if failed || flush_failed {
                                Err(EmitError)
                            } else {
                                Ok(())
                            });
                            failed = false;
                            if shutdown {
                                break;
                            }
                        }
                    }
                }
            })?;
        Ok((
            Self {
                service,
                resolver: Arc::new(resolver),
                queue: Arc::clone(&queue),
                detail: DetailLevel::Verbose,
                #[cfg(feature = "masking")]
                masking: Default::default(),
            },
            JsonLinesController {
                queue,
                worker: Some(worker),
            },
        ))
    }

    /// Apply host-configured masking before writing records.
    #[cfg(feature = "masking")]
    pub fn with_masking(mut self, masking: crate::masking::MaskingPolicy) -> Self {
        self.masking = masking;
        self
    }

    /// Set the highest requested optional detail.
    pub fn with_detail_level(mut self, detail: DetailLevel) -> Self {
        self.detail = detail;
        self
    }
}

impl EventHook for BufferedJsonLinesHook {
    fn enabled(&self, _: &crate::EventDescriptor, detail: DetailLevel) -> bool {
        detail <= self.detail
    }
    fn emit(&self, event: &Event<'_>) -> Result<(), EmitError> {
        let policy = (self.resolver)(event).ok_or(EmitError)?;
        let bytes = encode(
            self.service,
            event,
            policy,
            #[cfg(feature = "masking")]
            &self.masking,
        )?;
        let sender = match self.queue.sender.try_lock() {
            Ok(sender) => sender,
            Err(_) => {
                increment(&self.queue.counters.dropped);
                return Err(EmitError);
            }
        };
        let Some(sender) = sender.as_ref() else {
            increment(&self.queue.counters.dropped);
            return Err(EmitError);
        };
        increment(&self.queue.counters.pending);
        if sender.try_send(Message::Record(bytes)).is_err() {
            self.queue.counters.pending.fetch_sub(1, Ordering::Relaxed);
            increment(&self.queue.counters.dropped);
            return Err(EmitError);
        }
        Ok(())
    }
}

impl JsonLinesController {
    /// Read queue health without emitting another event.
    pub fn snapshot(&self) -> QueueSnapshot {
        let c = &self.queue.counters;
        QueueSnapshot {
            pending: c.pending.load(Ordering::Relaxed),
            dropped: c.dropped.load(Ordering::Relaxed),
            written: c.written.load(Ordering::Relaxed),
            writer_errors: c.writer_errors.load(Ordering::Relaxed),
        }
    }

    /// Wait for records accepted before this call and flush the writer.
    /// Errors since the previous flush are reported.
    pub fn flush(&self) -> Result<(), EmitError> {
        let (reply, result) = mpsc::channel();
        {
            let sender = self.queue.sender.lock().map_err(|_| EmitError)?;
            sender
                .as_ref()
                .ok_or(EmitError)?
                .send(Message::Flush(reply))
                .map_err(|_| EmitError)?;
        }
        result.recv().map_err(|_| EmitError)?
    }

    /// Stop accepting records, drain the queue, flush and join the worker.
    pub fn shutdown(mut self) -> Result<(), EmitError> {
        self.stop()
    }

    fn stop(&mut self) -> Result<(), EmitError> {
        let Some(worker) = self.worker.take() else {
            return Ok(());
        };
        let sender = self.queue.sender.lock().map_err(|_| EmitError)?.take();
        let result = if let Some(sender) = sender {
            let (reply, result) = mpsc::channel();
            sender
                .send(Message::Shutdown(reply))
                .map_err(|_| EmitError)
                .and_then(|_| result.recv().map_err(|_| EmitError))
                .and_then(|r| r)
        } else {
            Err(EmitError)
        };
        worker.join().map_err(|_| EmitError)?;
        result
    }
}

impl Drop for JsonLinesController {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}
