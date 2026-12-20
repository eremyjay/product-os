# Patchwork SSH host on Raspberry Pi

This Compose deployment builds the restricted Patchwork exchange host for Linux/ARM64. Use a 64-bit Raspberry Pi OS or another ARM64 Linux distribution with Docker Compose. SSH accepts public-key authentication only, disables interactive shells and forwarding, and forces each connection to `patchwork thread exchange serve`. Repository selectors are confined to `/data/repositories` by Patchwork.

## Local Docker trial

On an ARM64 Docker host such as Colima, start the profile on loopback from the `product-os-patchwork` directory:

```sh
PATCHWORK_BIND_ADDRESS=127.0.0.1 PATCHWORK_HOST_PORT=39222 docker compose -p patchwork-local-arm64 \
  -f deploy/raspberry-pi/compose.yaml up -d --build
```

The host-side port defaults to `2222`; set `PATCHWORK_HOST_PORT` if another local service already uses it. The container always listens on port `2222`.

The host data stays in `deploy/raspberry-pi/data/`, which is ignored by Git. Add a client public key before connecting:

```sh
docker compose -p patchwork-local-arm64 -f deploy/raspberry-pi/compose.yaml \
  exec -T -u patchwork patchwork \
  sh -c 'cat >> /data/ssh/authorized_keys' < ~/.ssh/id_ed25519.pub
```

Pin the generated server host key after verifying its fingerprint as described below. The Compose health status confirms only that the SSH listener answers a handshake; it does not validate repository contents or exchange recovery.

Create a disposable server repository as the unprivileged account:

```sh
docker compose -p patchwork-local-arm64 -f deploy/raspberry-pi/compose.yaml \
  exec -u patchwork patchwork sh -lc \
  'mkdir -p /data/repositories/demo && cd /data/repositories/demo && patchwork init'
```

Configure a client alias for `127.0.0.1:39222` using the verified host key and a private key matching the installed public key. Then use the native exchange-peer commands:

```sh
patchwork thread exchange peer add homelab --to patchwork-local --repository demo
patchwork thread exchange prefetch homelab
patchwork thread exchange publish main --peer homelab --set-destination
patchwork thread exchange publish
```

Use `--as <peer-thread>` when the local and peer thread names differ. Later publication uses the saved destination for the active local thread.

Stop the local service with `docker compose -p patchwork-local-arm64 -f deploy/raspberry-pi/compose.yaml down`; this retains the ignored `data/` directory.

## Configure and start

1. Copy this directory to a persistent Pi folder and enter it over SSH.
2. Copy `.env.example` to `.env` and set `PATCHWORK_BIND_ADDRESS` to the Pi LAN address. Host port 2222 is bound only to that address by default; `PATCHWORK_HOST_PORT` can override it.
3. Create `data/ssh/authorized_keys` and add each client's public key, one per line. Keep private keys on the clients.
4. Start the native ARM64 build with `docker compose -f compose.yaml up -d --build`.
5. Record the generated host key fingerprint with `ssh-keygen -lf data/ssh/ssh_host_ed25519_key.pub` and pin it on the client before the first exchange using the shared [SSH client setup](../ssh-client-setup.md).

The first start creates `data/ssh/` and `data/repositories/`. Back up the entire `data/` directory, including the SSH host key and repository contents. Do not expose port 2222 publicly for this prototype. Use a dedicated SSH alias with strict host-key checking, then configure a named exchange peer:

```sh
patchwork thread exchange peer add homelab --to patchwork-pi --repository demo
patchwork thread exchange prefetch homelab
patchwork thread exchange publish main --peer homelab --set-destination
```

The `data/` bind mount is the durable server state. The container filesystem is read-only apart from bounded `/run` and `/tmp` tmpfs mounts. The OpenSSH master starts as container root with only the capabilities listed in Compose; forced Patchwork sessions run as UID 10001. Preserve numeric ownership during backup; the detailed [backup, restore, health, and upgrade procedures](../ugreen/README.md) apply here too. The Compose health state checks SSH listener readiness; repository verification and an exchange are still required after restore or upgrade. ARM64 is configured as a deployment target; record an end-to-end Pi run before treating the platform as supported.
