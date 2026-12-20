//! API smoke tests.

#![cfg(feature = "net")]

use product_os_io_uring::{
    io_uring_backend_available, sqpoll_available, AcceptServer, BackendKind, BackendPreference,
    Error, RuntimeConfig,
};

#[test]
fn accept_server_new_resolves_backend() {
    let cfg = RuntimeConfig::builder()
        .workers(1)
        .backend(BackendPreference::Auto)
        .pin_cores(false)
        .build();
    let server = AcceptServer::new(cfg).unwrap();
    if cfg!(target_os = "linux") {
        assert_eq!(server.backend_used(), BackendKind::IoUring);
    } else {
        assert_eq!(server.backend_used(), BackendKind::Portable);
    }
}

#[test]
fn feature_probes_match_os() {
    assert_eq!(io_uring_backend_available(), cfg!(target_os = "linux"));
    assert_eq!(sqpoll_available(), cfg!(target_os = "linux"));
}

#[test]
fn error_display_is_informative() {
    let err = Error::UnsupportedFeature {
        feature: "sqpoll",
        reason: "linux only",
    };
    let s = err.to_string();
    assert!(s.contains("sqpoll"));
    assert!(s.contains("linux only"));
}
