//! Config-focused integration tests.

use product_os_io_uring::{BackendPreference, BufferPoolConfig, RuntimeConfig};

#[test]
fn builder_advanced_flags_round_trip() {
    let cfg = RuntimeConfig::builder()
        .workers(4)
        .ring_entries(64)
        .sqpoll(50)
        .sqpoll_cpu(1)
        .iopoll(true)
        .register_buffers(BufferPoolConfig::new(4096, 16))
        .backend(BackendPreference::Portable)
        .strict_uring_features(false)
        .build();

    assert_eq!(cfg.num_workers(), 4);
    assert_eq!(cfg.ring_entries(), 64);
    assert_eq!(cfg.sqpoll_idle_ms(), Some(50));
    assert_eq!(cfg.sqpoll_cpu(), Some(1));
    assert!(cfg.iopoll());
    assert_eq!(
        cfg.register_buffers(),
        Some(BufferPoolConfig::new(4096, 16))
    );
}
