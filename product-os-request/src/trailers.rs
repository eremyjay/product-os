//! Response trailer metadata shared with the response body reader.

use product_os_http::HeaderMap;
use std::{
    fmt,
    sync::{Arc, Mutex},
};

/// Read-only trailers from a response. Keep a clone while consuming a stream.
/// Completion remains false if the body was dropped or failed before EOF.
#[derive(Clone, Default)]
pub struct ResponseTrailers(Arc<Mutex<Option<Option<HeaderMap>>>>);

impl ResponseTrailers {
    /// Whether the response body and its trailers were read successfully.
    pub fn is_complete(&self) -> bool {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    /// Return the received trailers, if present. Values may be sensitive.
    pub fn get(&self) -> Option<HeaderMap> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .and_then(Clone::clone)
    }

    pub(crate) fn complete(&self, trailers: Option<HeaderMap>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(trailers);
    }
}

impl fmt::Debug for ResponseTrailers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResponseTrailers")
            .field("complete", &self.is_complete())
            .finish_non_exhaustive()
    }
}
