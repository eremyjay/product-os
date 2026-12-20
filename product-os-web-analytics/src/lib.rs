//! Provider-neutral Product OS analytics event contract.

#[cfg(feature = "store-outbox")]
pub mod capture_events;
mod destination;
#[cfg(feature = "store-outbox")]
mod dispatcher;
mod event;
#[cfg(feature = "ga4")]
pub mod events;
#[cfg(feature = "store-outbox")]
pub mod outbox_events;
#[cfg(feature = "store-outbox")]
mod store;

pub use destination::{AnalyticsDestination, DestinationError};
#[cfg(feature = "store-outbox")]
pub use dispatcher::{AnalyticsDispatcher, DispatchError, DispatchReport, DispatcherConfig};
pub use event::{
    AnalyticsEvent, BrowserEvent, Environment, EventContext, EventName, EventSource,
    EventValidationError, Screen,
};

#[cfg(feature = "store-outbox")]
pub use store::{AnalyticsCapture, AnalyticsCaptureError, StoreAnalyticsCapture};

#[cfg(feature = "ga4")]
pub mod ga4;

#[cfg(all(test, feature = "store-outbox"))]
mod test_support;
