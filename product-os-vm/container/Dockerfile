# The build context is the public crate collection. The VM owns the
# vendored tunnel engine it needs to build its workload image.
# `tun2proxy` intentionally tracks current networking crates; its unresolved
# vendor dependency set currently requires Rust 1.90. This stage is discarded
# after the tunnel binary is copied into the minimal workload runtime image.
FROM rust:1.90-slim-bookworm AS builder
WORKDIR /build
RUN apt-get update \
    && apt-get install -y --no-install-recommends build-essential pkg-config \
    && rm -rf /var/lib/apt/lists/*

COPY product-os-vm/vendor/tun2proxy /build/tun2proxy
COPY product-os-vm/vendor/udp-stream /build/udp-stream
COPY product-os-vm/container/socks_capture_adapter.rs /build/socks_capture_adapter.rs
COPY product-os-vm/container/tun2proxy-config.toml /build/tun2proxy/.cargo/config.toml
WORKDIR /build/tun2proxy
# The vendored source normally receives these through its upstream release
# script. Docker builds are intentionally source-only, so supply stable build
# metadata rather than relying on a `.git` directory in the context.
ENV GIT_HASH=product-os-vm-container BUILD_TIME=container-build
RUN --mount=type=cache,target=/cache/tun2proxy-target \
    --mount=type=cache,target=/usr/local/cargo/registry \
    CARGO_TARGET_DIR=/cache/tun2proxy-target cargo build --release --bin tun2proxy-bin \
    && mkdir -p /build/out \
    && cp /cache/tun2proxy-target/release/tun2proxy-bin /build/out/tun2proxy-bin \
    && rustc --edition=2021 -C opt-level=2 /build/socks_capture_adapter.rs -o /build/out/product-os-vm-socks-adapter

FROM debian:bookworm-slim
USER root
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates iproute2 python3 \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder /build/out/tun2proxy-bin /usr/local/bin/tun2proxy-bin
COPY --from=builder /build/out/product-os-vm-socks-adapter /usr/local/bin/product-os-vm-socks-adapter
COPY product-os-vm/container/entrypoint.sh /usr/local/bin/product-os-vm-entrypoint
RUN chmod 0755 /usr/local/bin/product-os-vm-entrypoint
ENTRYPOINT ["/usr/local/bin/product-os-vm-entrypoint"]
