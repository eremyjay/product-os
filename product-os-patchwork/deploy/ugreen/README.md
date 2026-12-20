# Patchwork SSH host on UGREEN NAS

This Compose deployment runs the Patchwork remote exchange endpoint in a Linux/amd64 container. SSH accepts public-key authentication only, disables interactive shells and forwarding, and forces each connection to `patchwork thread exchange serve`. Repository selectors are confined to `/data/repositories` by Patchwork. The same Dockerfile can build for ARM64; use the Raspberry Pi Compose deployment for 64-bit Pi systems.

## Prerequisites

- A UGREEN NAS with Docker support and an x86-64/amd64 CPU.
- Docker Compose on the NAS.
- SSH access to the NAS for deployment.
- A stable NAS LAN address.

## Configure and start

1. Copy this directory to a persistent NAS folder and enter it over SSH.
2. Copy `.env.example` to `.env` and set `PATCHWORK_BIND_ADDRESS` to the NAS LAN address. This binds port 2222 to that address only.
3. Create `data/ssh/authorized_keys` and add the client's public key, one key per line. Keep the matching private key on the client. For example, copy a `.pub` file from the client with `scp` and place it at this path.
4. Start the service with `docker compose -f compose.yaml up -d --build`.
5. Record the generated host key fingerprint with `ssh-keygen -lf data/ssh/ssh_host_ed25519_key.pub` and pin it on the client before the first exchange using the shared [SSH client setup](../ssh-client-setup.md).

The first start creates `data/ssh/` and `data/repositories/`. Keep the entire `data/` directory on persistent storage. Do not expose port 2222 to the public internet for this proof.

## Back up and restore

Create a dated backup while the host is stopped so the repository snapshot is consistent, and preserve numeric ownership and permissions. Record the deployed image ID beside the archive so both data and executable can be traced:

```sh
BACKUP="patchwork-data-$(date -u +%Y%m%dT%H%M%SZ).tar.gz"
docker image inspect patchwork-ssh:ugreen-amd64 --format '{{.Id}}' > "$BACKUP.image-id"
docker compose -f compose.yaml stop patchwork
tar --numeric-owner -czpf "$BACKUP" data
docker compose -f compose.yaml up -d
```

To restore, stop the host, move the current data directory aside, extract the backup, then start and verify it:

```sh
docker compose -f compose.yaml stop patchwork
mv data data.before-restore
mkdir data
tar --numeric-owner -xzpf patchwork-data-backup.tar.gz
docker compose -f compose.yaml run --rm --no-deps --entrypoint /bin/sh patchwork -c \
  'chown -R 10001:10001 /data/repositories && chown 10001:10001 /data/ssh/authorized_keys && chown 0:0 /data/ssh/ssh_host_ed25519_key /data/ssh/ssh_host_ed25519_key.pub'
docker compose -f compose.yaml up -d
docker compose -f compose.yaml exec -u patchwork patchwork sh -lc \
  'for repo in /data/repositories/*; do [ ! -d "$repo/.patchwork" ] || (cd "$repo" && patchwork verify); done'
```

Keep the restored `data/ssh/ssh_host_ed25519_key` so clients see the same server identity. Retain `data.before-restore` until the repository checks and one remote exchange succeed. The OpenSSH master starts as container root with only the capabilities listed in Compose; forced Patchwork sessions run as UID 10001. Preserve repository ownership when moving data between NAS volumes.

## Health and upgrades

Compose marks the service healthy after `ssh-keyscan` completes an SSH handshake with the local listener. Check it with `docker compose -f compose.yaml ps`; a healthy SSH listener does not replace repository verification or a remote exchange check. Compose gives `sshd` up to 30 seconds to stop cleanly. Use `docker compose stop` before backups and do not force-remove a running host during an exchange.

Before an upgrade, create and retain a dated data backup and its `.image-id` file. Keep the previous image available by saving its ID under a rollback tag before rebuilding:

```sh
PREVIOUS_IMAGE=$(docker image inspect patchwork-ssh:ugreen-amd64 --format '{{.Id}}')
docker image tag "$PREVIOUS_IMAGE" patchwork-ssh:rollback
docker compose -f compose.yaml build --pull
docker compose -f compose.yaml up -d
docker compose -f compose.yaml ps
```

After an upgrade, verify every repository and perform one fetch/push exchange before deleting the backup or rollback image. If verification fails, stop the service, restore the data backup, tag the saved image ID back to `patchwork-ssh:ugreen-amd64`, and start the service. Do not run two image versions against the same data directory at once.

Monitor free space on the host filesystem that contains `data/` and alert before it is exhausted; Patchwork does not currently emit host-level disk alerts. OpenSSH verbose logs identify the account, client address, and accepted key fingerprint, but do not contain private-key material. Restrict access and retention for Docker logs; never copy private keys or passwords into the server data directory or command arguments.

## Create a remote repository

Create each repository under `data/repositories/`, then initialize it as the `patchwork` user. For example:

```sh
docker compose -f compose.yaml exec -u patchwork patchwork sh -lc \
  'mkdir -p /data/repositories/demo && cd /data/repositories/demo && patchwork init'
```

On the client, configure the `patchwork-nas` SSH alias as described in [SSH client setup](../ssh-client-setup.md). Then configure an exchange peer and prefetch/publish threads:

```sh
patchwork thread exchange peer add homelab --to patchwork-nas --repository demo
patchwork thread exchange prefetch homelab
patchwork thread exchange publish main --peer homelab --set-destination
patchwork thread exchange publish
```

Use `--as <peer-thread>` when local and peer thread names differ. Later publication uses the saved destination for the active local thread.

Prefetch updates exchange tips without changing the local active thread or Workloom. Publication is guarded by a fast-forward check and the server's observed tip. The direct `patchwork thread exchange publish|list|receive` commands remain available. The server forces the exchange command regardless of the client's requested SSH command. The account has no interactive shell, SFTP, port forwarding, or password login.

The Raspberry Pi ARM64 Compose example is documented in [deploy/raspberry-pi](../raspberry-pi/README.md). Its target architecture is configured but has not yet been run through the end-to-end validation gate.
