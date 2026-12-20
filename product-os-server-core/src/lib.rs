//! Shared HTTP transport lifecycle for Product OS servers.
pub mod config;
pub use config::{Http3Config, TlsMode};
pub mod connection_id;
pub use connection_id::ConnectionId;
pub mod events;
pub mod listener_accept;
pub mod listener_task_observation;
pub use listener_task_observation::ServerShutdown;
pub mod request_body_observation;
pub mod request_context;
pub mod request_service_observation;
pub mod response_body_observation;
pub mod tcp_io_registry;
pub mod upgrade_observation;
pub use upgrade_observation::WebSocketUpgradeObserver;
#[cfg(feature = "tls")]
pub mod tls;
pub mod unwind_observation;

#[derive(Clone, Copy, Debug)]
pub struct IngressSpanOwned;
pub mod response_advertisement;
