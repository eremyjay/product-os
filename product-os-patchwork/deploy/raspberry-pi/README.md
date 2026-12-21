# Patchwork SSH host on Raspberry Pi

This Compose deployment builds the restricted Patchwork exchange host for Linux/ARM64. Use a 64-bit Raspberry Pi OS or another ARM64 Linux distribution with Docker Compose. SSH accepts public-key authentication only, disables interactive shells and forwarding, and forces each connection to `patchwork thread exchange serve`. Repository selectors are confined to `/data/repositories` by Patchwork.

## Configure and start

1. Copy this directory to persistent storage on the Pi.
2. Copy `.env.example` to `.env` and set `PATCHWORK_BIND_ADDRESS` to the Pi LAN address. Host port 2222 is bound only to that address by default. The `PATCHWORK_HOST_PORT` can override it.
3. Create `data/ssh/authorized_keys` and add each client's public key, one per line. Keep private keys on the clients.
4. Start the ARM64 service with `docker compose -f compose.yaml up -d --build`.
5. Record the generated host key fingerprint with `ssh-keygen -lf data/ssh/ssh_host_ed25519_key.pub` and pin it on the client before the first exchange using the shared [SSH client setup](../ssh-client-setup.md).

The first start creates `data/ssh/` and `data/repositories/`. Back up the entire `data/` directory, including the SSH host key and repository contents. Do not expose port 2222 publicly for this prototype. Use a dedicated SSH alias with strict host-key checking, then configure a named exchange peer:

```sh
patchwork thread exchange peer add homelab --to patchwork-pi --repository demo
patchwork thread exchange prefetch homelab
patchwork thread exchange publish main --peer homelab --set-destination
```
The `data/` bind mount is the durable server state. The container filesystem is read-only
apart from bounded `/run` and `/tmp` tmpfs mounts. The OpenSSH master starts as container
root with only the capabilities listed in Compose. Forced Patchwork sessions run as UID
10001.

Preserve numeric ownership during backup. The detailed [backup, restore, health, and
upgrade procedures](../ugreen/README.md) apply here too. The Compose health state checks
SSH listener readiness. Repository verification and an exchange are still required after
restore or upgrade.
