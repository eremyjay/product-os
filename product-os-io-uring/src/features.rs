//! Linux capability probes for io_uring features.
//!
//! On non-Linux targets these helpers return conservative defaults.

/// Whether this build can use the io_uring backend.
#[must_use]
pub fn io_uring_backend_available() -> bool {
    cfg!(target_os = "linux")
}

/// SQPOLL is a Linux io_uring setup flag; availability depends on kernel/caps at runtime.
///
/// This returns `true` on Linux builds (setup may still fail at ring creation).
#[must_use]
pub fn sqpoll_available() -> bool {
    cfg!(target_os = "linux")
}

/// IOPOLL is a Linux io_uring setup flag (typically for `O_DIRECT` workloads).
#[must_use]
pub fn iopoll_available() -> bool {
    cfg!(target_os = "linux")
}

/// Kernel registered/provided buffers are Linux-only in this crate.
#[must_use]
pub fn registered_buffers_available() -> bool {
    cfg!(target_os = "linux")
}
