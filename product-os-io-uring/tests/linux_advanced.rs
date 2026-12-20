//! Linux advanced-mode smoke tests (ignored when unavailable).

#![cfg(target_os = "linux")]

use product_os_io_uring::{
    apply_uring_builder, AcceptServer, BackendPreference, BufferPoolConfig, FnHandler,
    RegisteredBuffers, RuntimeConfig,
};

#[test]
fn sqpoll_builder_constructs() {
    let cfg = RuntimeConfig::builder()
        .workers(1)
        .backend(BackendPreference::IoUring)
        .sqpoll(100)
        .pin_cores(false)
        .build();
    let _builder = apply_uring_builder(&cfg);
}

#[test]
fn iopoll_builder_constructs() {
    let cfg = RuntimeConfig::builder()
        .iopoll(true)
        .backend(BackendPreference::IoUring)
        .build();
    let _builder = apply_uring_builder(&cfg);
}

#[test]
#[ignore = "requires io_uring runtime context; run manually on Linux"]
fn register_buffers_inside_runtime() {
    let cfg = RuntimeConfig::builder()
        .backend(BackendPreference::IoUring)
        .register_buffers(BufferPoolConfig::new(1024, 8))
        .build();
    let builder = apply_uring_builder(&cfg);
    builder.start(async {
        let reg = RegisteredBuffers::register(BufferPoolConfig::new(1024, 8));
        assert!(reg.is_ok());
    });
}

#[test]
fn accept_server_new_iouring() {
    let cfg = RuntimeConfig::builder()
        .backend(BackendPreference::IoUring)
        .workers(1)
        .build();
    let server = AcceptServer::new(cfg).unwrap();
    assert!(matches!(
        server.backend_used(),
        product_os_io_uring::BackendKind::IoUring
    ));
    let _ = FnHandler::new(
        |_s: product_os_io_uring::AcceptedStream, _p: std::net::SocketAddr| async {},
    );
}
