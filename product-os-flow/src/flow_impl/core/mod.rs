//! Core routing infrastructure

pub mod body;
pub mod handler;
pub mod radix_tree;
pub mod service;

pub mod extract;
pub mod response;

pub use extract::{FromRequest, FromRequestParts};
pub use response::IntoResponse;

pub use handler::Handler;
pub use radix_tree::RadixTree;
pub use service::HandlerService;
