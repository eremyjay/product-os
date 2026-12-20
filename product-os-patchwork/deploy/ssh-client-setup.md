# Patchwork SSH client setup

The NAS and Raspberry Pi hosts use the same SSH exchange protocol. Configure one SSH alias per host so Patchwork can use the host name, port, key, and pinned server identity without storing credentials in the repository.

All keys listed in the host's `authorized_keys` connect as the same restricted `patchwork` account and share access to the configured repository root. This is suitable for one trusted operator, not separate users with different repository or action permissions.

## Verify and pin the server key

Read the host-key fingerprint on the NAS/Pi through a trusted administrative connection:

```sh
ssh-keygen -lf data/ssh/ssh_host_ed25519_key.pub
```

On the client, download the candidate public host key and compare its fingerprint with the value read on the host before adding it to `known_hosts`:

```sh
ssh-keyscan -p 2222 -t ed25519 192.168.0.10 > /tmp/patchwork-host-key
ssh-keygen -lf /tmp/patchwork-host-key
```

After the fingerprints match, pin the key:

```sh
cat /tmp/patchwork-host-key >> ~/.ssh/known_hosts
chmod 0600 ~/.ssh/known_hosts
```

Replace `192.168.0.10` with the host's LAN address. If the host key changes after a reinstall or restore, verify the new fingerprint through the trusted administrative connection before replacing the saved entry.

## Configure the SSH alias

Add the applicable host block to the client's `~/.ssh/config` and change the LAN address and identity file as needed:

```sshconfig
Host patchwork-nas
  HostName 192.168.0.10
  User patchwork
  Port 2222
  IdentityFile ~/.ssh/id_ed25519_patchwork
  IdentitiesOnly yes
  StrictHostKeyChecking yes

Host patchwork-pi
  HostName 192.168.0.20
  User patchwork
  Port 2222
  IdentityFile ~/.ssh/id_ed25519_patchwork
  IdentitiesOnly yes
  StrictHostKeyChecking yes
```

Use the value after `Host` in `patchwork thread exchange peer add ... --to <alias>`. Keep the private key on the client; only its `.pub` file belongs in the host's `data/ssh/authorized_keys`.
