#![cfg(all(feature = "core", feature = "executor_tokio", feature = "ws", feature = "sse", feature = "csrf", feature = "cors", feature = "compression", feature = "middleware", feature = "form", feature = "multipart", feature = "validation", feature = "extract_headers"))]

#[path = "backend_contract/support.rs"]
mod backend_contract_support;
#[path = "backend_contract/cancellation.rs"]
mod cancellation;
#[path = "backend_contract/contract.rs"]
mod contract;
#[path = "backend_contract/cors_contract.rs"]
mod cors_contract;
#[path = "backend_contract/custom_types.rs"]
mod custom_types;
#[path = "backend_contract/extractors.rs"]
mod extractors;
#[path = "backend_contract/lifecycle.rs"]
mod lifecycle;
#[path = "backend_contract/metrics_contract.rs"]
mod metrics_contract;
#[path = "backend_contract/middleware_contract.rs"]
mod middleware_contract;
#[path = "backend_contract/readiness.rs"]
mod readiness;
#[path = "backend_contract/registration.rs"]
mod registration;
#[path = "backend_contract/routing_contract.rs"]
mod routing_contract;
#[path = "backend_contract/shared_extractor_contract.rs"]
mod shared_extractor_contract;
#[path = "backend_contract/shared_facade.rs"]
mod shared_facade;
#[path = "backend_contract/sse_contract.rs"]
mod sse_contract;
#[path = "backend_contract/websocket_contract.rs"]
mod websocket_contract;
#[path = "backend_contract/websocket_protocols.rs"]
mod websocket_protocols;

#[cfg(all(feature = "framework_axum", feature = "legacy-api"))]
#[path = "backend_contract/legacy_exports.rs"]
#[allow(dead_code)]
mod legacy_exports;
