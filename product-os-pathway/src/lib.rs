//! Protocol-independent asynchronous service primitives.
//!
//! Services may borrow both themselves and the request context. The core has
//! no runtime or Tower dependency; runtime and thread-safety requirements are
//! imposed where a caller chooses to spawn work.
#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]

mod adaptive;
mod admission;
mod balance;
mod boxed;
mod breaker;
mod breaker_wrapper;
mod cancellation;
#[cfg(feature = "tower-compat")]
pub mod compat;
mod context;
mod error;
mod execute;
mod hedge;
mod hedge_wrapper;
#[cfg(feature = "http-body")]
mod http_body;
#[cfg(feature = "http-body")]
mod http_body_wrapper;
mod limit_wrapper;
mod metadata;
#[cfg(feature = "middleware")]
mod middleware;
mod priority;
mod rate;
mod rate_wrapper;
mod retry;
mod retry_wrapper;
mod runtime;
mod service;
mod tenant;
mod time_wrapper;
mod wake;
mod wrapper;

pub use adaptive::{AdaptiveConcurrency, AdaptiveLimitError};
pub use admission::{Acquire, AdmissionError, AdmissionPolicy, ConcurrencyLimit, Permit};
pub use balance::{
    refresh_discovery, DestinationError, DestinationHandle, DestinationLease, DestinationPool,
    DiscoveryEntry, DiscoveryError, DiscoverySnapshot, DiscoverySource,
};
pub use boxed::{BoxService, BoxWrapper, SendBoxFuture, SendBoxService, SendBoxWrapper};
pub use breaker::{
    BreakerConfigError, BreakerPermit, BreakerRejection, BreakerState, CircuitBreaker,
};
pub use breaker_wrapper::{
    BreakerExecutionError, BreakerOutcome, CircuitBreakerFuture, CircuitBreakerService,
    CircuitBreakerWrapper,
};
pub use cancellation::{CancellationToken, Cancelled};
pub use context::RequestContext;
pub use error::ExecutionError;
pub use execute::{execute_admitted, execute_priority_admitted, execute_with_context};
pub use hedge::{execute_hedged, HedgeError};
pub use hedge_wrapper::{Hedge, HedgeWrapper, SendHedge, SendHedgeWrapper};
#[cfg(feature = "http-body")]
pub use http_body::PermitBody;
#[cfg(feature = "http-body")]
pub use http_body_wrapper::{BodyConcurrency, BodyConcurrencyFuture, BodyConcurrencyWrapper};
pub use limit_wrapper::{Concurrency, ConcurrencyFuture, ConcurrencyWrapper};
pub use metadata::{Metadata, MetadataBuilder, MetadataError};
#[cfg(feature = "middleware")]
pub use middleware::{
    BeforeResult, BeforeResultBoxBody, ProductOSMiddleware, ProductOSMiddlewareAsync,
    ProductOSMiddlewareBoxBody, ProductOSMiddlewareBoxBodyAsync, ProductOSMiddlewareSync,
    RequestData,
};
pub use priority::{Priority, PriorityAcquire, PriorityConcurrencyLimit, PriorityPermit};
pub use rate::{FixedWindow, RateError, RateOutcome, TokenBucket};
pub use rate_wrapper::{
    RateControl, RateExecutionError, RateLimit, RateLimitFuture, RateLimitWrapper,
};
pub use retry::{
    execute_retry, AttemptBudget, NeverReplay, Replay, RetryConfig, RetryConfigError, RetryError,
};
pub use retry_wrapper::{Retry, RetryWrapper, SendRetry, SendRetryWrapper};
#[cfg(feature = "tokio-runtime")]
pub use runtime::TokioRuntime;
pub use runtime::{Spawn, TaskError, Timer};
pub use service::{service_fn, service_fn_with_context, ContextFnService, FnService, Service};
pub use tenant::{TenantError, TenantLimit, TenantPermit};
pub use time_wrapper::{
    Deadline, DeadlineFuture, DeadlineWrapper, SendTimeout, SendTimeoutWrapper, Timeout,
    TimeoutError, TimeoutWrapper,
};
pub use wrapper::{
    from_fn, map_error, map_request, map_response, recover, send_from_fn, wrapper_fn, FnWrapper,
    FromFnService, FromFnWrapper, Identity, LocalBoxFuture, MapError, MapErrorFuture,
    MapErrorWrapper, MapRequest, MapRequestWrapper, MapResponse, MapResponseFuture,
    MapResponseWrapper, Recover, RecoverFuture, RecoverWrapper, SendFromFnService,
    SendFromFnWrapper, ServiceBuilder, ServiceWrapper, WrapperStack,
};
