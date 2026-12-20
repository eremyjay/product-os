//! Kernel-registered fixed buffers for Linux io_uring.
//!
//! On non-Linux platforms, registration APIs return [`crate::Error::UnsupportedFeature`].
//! Use [`crate::buffer`] for a portable userspace pool.

use crate::config::BufferPoolConfig;
use crate::error::{Error, Result};

/// Handle to buffers registered with the current io_uring runtime.
///
/// On Linux with the `advanced` feature this wraps `tokio_uring::buf::fixed`.
/// Registration must occur on the worker thread after the uring runtime has started.
pub struct RegisteredBuffers {
    #[cfg(all(target_os = "linux", feature = "advanced"))]
    registry: tokio_uring::buf::fixed::FixedBufRegistry<Vec<u8>>,
    #[cfg(not(all(target_os = "linux", feature = "advanced")))]
    _priv: (),
    config: BufferPoolConfig,
}

impl std::fmt::Debug for RegisteredBuffers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegisteredBuffers")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl RegisteredBuffers {
    /// Configuration used to build this pool.
    #[must_use]
    pub fn config(&self) -> BufferPoolConfig {
        self.config
    }

    /// Register a new fixed buffer pool with the current io_uring runtime.
    ///
    /// Must be called from inside a `tokio_uring` runtime (worker task).
    pub fn register(config: BufferPoolConfig) -> Result<Self> {
        if config.buf_size == 0 || config.num_buffers == 0 {
            return Err(Error::BufferRegister(
                "buf_size and num_buffers must be non-zero".into(),
            ));
        }

        #[cfg(all(target_os = "linux", feature = "advanced"))]
        {
            let buffers = (0..config.num_buffers)
                .map(|_| vec![0u8; config.buf_size])
                .collect::<Vec<_>>();
            let registry = tokio_uring::buf::fixed::FixedBufRegistry::new(buffers);
            registry.register().map_err(Error::Io)?;
            Ok(Self { registry, config })
        }

        #[cfg(not(all(target_os = "linux", feature = "advanced")))]
        {
            let _ = config;
            Err(Error::UnsupportedFeature {
                feature: "registered_buffers",
                reason: "requires Linux and the `advanced` feature",
            })
        }
    }

    /// Access the underlying fixed-buffer registry (Linux + `advanced` only).
    #[cfg(all(target_os = "linux", feature = "advanced"))]
    pub fn registry(&self) -> &tokio_uring::buf::fixed::FixedBufRegistry<Vec<u8>> {
        &self.registry
    }
}

/// Allocate buffer vectors suitable for registration without registering yet.
#[must_use]
pub fn allocate_buffer_vecs(config: BufferPoolConfig) -> Vec<Vec<u8>> {
    (0..config.num_buffers)
        .map(|_| vec![0u8; config.buf_size])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_zero_sizes() {
        let err = RegisteredBuffers::register(BufferPoolConfig::new(0, 8)).unwrap_err();
        assert!(matches!(err, Error::BufferRegister(_)));
    }

    #[test]
    fn allocate_buffer_vecs_len() {
        let v = allocate_buffer_vecs(BufferPoolConfig::new(64, 4));
        assert_eq!(v.len(), 4);
        assert_eq!(v[0].len(), 64);
    }
}
