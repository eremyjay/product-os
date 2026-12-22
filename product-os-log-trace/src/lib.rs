#![cfg_attr(not(feature = "std"), no_std)]
#![warn(missing_docs)]
#![forbid(unsafe_code)]

//! Consumer-configured structured event hooks for Product OS crates.
//!
//! Producers publish stable event codes and constrained values. They do not
//! choose a severity, render a message, or select a sink. The consuming
//! application owns that policy and injects a [`LogTrace`] into the relevant
//! builders or request state.
//!
//! # Example
//!
//! ```
//! use product_os_log_trace::{Event, EventCode, EventDescriptor, EventField,
//!     FieldDescriptor, FieldValue, LogTrace, NullHook};
//!
//! static FIELDS: &[FieldDescriptor] = &[
//!     FieldDescriptor::code("outcome", "Decision outcome category"),
//! ];
//! static LOGIN: EventDescriptor = EventDescriptor::new(
//!     EventCode::new("product_os.auth.login.completed"),
//!     "Login decision completed",
//!     "Emitted after the login flow has reached a final allow or deny decision.",
//!     FIELDS,
//! );
//! static HOOK: NullHook = NullHook;
//! let log_trace = LogTrace::from_static(&HOOK);
//! let _ = log_trace.emit(&Event::new(&LOGIN, &[
//!     EventField::new("outcome", FieldValue::Code("allowed")),
//! ]));
//! ```

#[cfg(feature = "alloc")]
extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

#[cfg(target_has_atomic = "ptr")]
mod dispatch;
#[cfg(target_has_atomic = "ptr")]
pub use dispatch::{DispatchCounters, DispatchSnapshot};

#[cfg(feature = "diagnostics")]
pub mod diagnostics;

#[cfg(feature = "tracing")]
#[path = "tracing_adapter.rs"]
pub mod tracing;

#[cfg(feature = "tracing")]
pub mod json_lines;

#[cfg(feature = "spans")]
pub mod spans;

#[cfg(feature = "opentelemetry")]
pub mod opentelemetry;

mod diagnostic_text;
mod event;
pub use diagnostic_text::{DiagnosticText, MAX_DIAGNOSTIC_TEXT_BYTES};
mod explanation;
mod identifier;
mod location;
#[cfg(feature = "masking")]
pub mod masking;
pub mod metrics;
pub use location::{CodeLocation, CodeLocationError};
mod hook;

pub use explanation::{Explanation, ExplanationError, MAX_EXPLANATION_BYTES};

pub use event::{
    Event, EventCode, EventContext, EventDescriptor, EventField, EventOutcome, FieldDescriptor,
    FieldKind, FieldValue, Identifier, Measurement, MeasurementUnit, RouteTemplate, SchemaError,
    SpanIdentifier,
};
#[cfg(feature = "alloc")]
pub use hook::CompositeHook;
pub use hook::{DetailLevel, DispatchError, EmitError, EventHook, LogTrace, NullHook};

/// Marks a request whose server span is owned by the transport.
#[derive(Clone, Copy, Debug)]
pub struct IngressSpanOwned;
