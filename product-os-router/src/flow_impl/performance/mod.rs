//! Performance optimizations

pub mod buffer_pool;
pub mod simd;

#[cfg(feature = "flow_perf_native")]
pub mod io_uring;

#[cfg(feature = "flow_perf_native")]
pub mod thread_per_core;

#[cfg(feature = "flow_perf_portable")]
pub mod portable_server;

mod flow_server;
pub use flow_server::FlowServer;

#[cfg(any(feature = "flow_perf_native", feature = "flow_perf_portable"))]
mod connection_observation;
