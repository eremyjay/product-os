FROM --platform=$BUILDPLATFORM rust:1.94-bookworm AS build

ARG TARGETARCH

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src

RUN set -eu; \
    host_arch="$(dpkg --print-architecture)"; \
    case "${host_arch}:${TARGETARCH}" in \
        amd64:amd64) rust_target=x86_64-unknown-linux-gnu ;; \
        arm64:arm64) rust_target=aarch64-unknown-linux-gnu ;; \
        arm64:amd64) \
            rust_target=x86_64-unknown-linux-gnu; \
            apt-get update; \
            apt-get install -y --no-install-recommends gcc-x86-64-linux-gnu libc6-dev-amd64-cross; \
            rm -rf /var/lib/apt/lists/*; \
            rustup target add "$rust_target"; \
            export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc; \
            export CC_x86_64_unknown_linux_gnu=x86_64-linux-gnu-gcc; \
            export AR_x86_64_unknown_linux_gnu=x86_64-linux-gnu-ar ;; \
        amd64:arm64) \
            rust_target=aarch64-unknown-linux-gnu; \
            apt-get update; \
            apt-get install -y --no-install-recommends gcc-aarch64-linux-gnu libc6-dev-arm64-cross; \
            rm -rf /var/lib/apt/lists/*; \
            rustup target add "$rust_target"; \
            export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc; \
            export CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc; \
            export AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar ;; \
        *) echo "unsupported Docker build architecture ${host_arch}:${TARGETARCH}" >&2; exit 1 ;; \
    esac; \
    cargo build --release --locked --no-default-features --bin patchwork --target "$rust_target"; \
    install -D "target/${rust_target}/release/patchwork" /out/patchwork

FROM debian:bookworm-slim

RUN apt-get update \
    && apt-get install -y --no-install-recommends openssh-server ca-certificates openssl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --system --gid 10001 patchwork \
    && useradd --system --uid 10001 --gid patchwork --home-dir /home/patchwork --shell /bin/sh patchwork \
    && usermod --password "$(openssl passwd -6 "$(openssl rand -base64 48)")" patchwork \
    && install -d -o root -g root -m 0755 /run/sshd /var/empty \
    && install -d -o patchwork -g patchwork -m 0700 /home/patchwork

COPY --from=build /out/patchwork /usr/local/bin/patchwork
COPY deploy/ugreen/sshd_config /etc/ssh/sshd_config
COPY deploy/ugreen/entrypoint.sh /usr/local/sbin/patchwork-entrypoint

RUN chmod 0755 /usr/local/bin/patchwork /usr/local/sbin/patchwork-entrypoint

ENV PATCHWORK_EXCHANGE_ROOT=/data/repositories
EXPOSE 2222
VOLUME ["/data"]
ENTRYPOINT ["/usr/local/sbin/patchwork-entrypoint"]
