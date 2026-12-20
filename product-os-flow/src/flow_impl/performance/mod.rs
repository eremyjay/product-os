//! Performance optimizations

pub mod buffer_pool;
pub mod simd;

#[cfg(feature = "perf-native")]
pub mod io_uring;

#[cfg(feature = "perf-native")]
pub mod thread_per_core;

#[cfg(feature = "perf-portable")]
pub mod portable_server;

mod flow_server;
pub use flow_server::FlowServer;

#[cfg(any(feature = "perf-native", feature = "perf-portable"))]
mod connection_observation;
