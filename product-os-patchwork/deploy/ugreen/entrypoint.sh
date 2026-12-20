#!/bin/sh
set -eu

data_root=/data
ssh_dir="$data_root/ssh"
repository_root="$data_root/repositories"
host_key="$ssh_dir/ssh_host_ed25519_key"

mkdir -p "$ssh_dir" "$repository_root" /run/sshd
chown patchwork:patchwork "$ssh_dir" "$repository_root"
chmod 0755 "$ssh_dir"
chmod 0750 "$repository_root"

if [ ! -e "$ssh_dir/authorized_keys" ]; then
    install -o patchwork -g patchwork -m 0600 /dev/null "$ssh_dir/authorized_keys"
fi
chown patchwork:patchwork "$ssh_dir/authorized_keys"
chmod 0600 "$ssh_dir/authorized_keys"

if [ ! -s "$host_key" ]; then
    ssh-keygen -q -t ed25519 -N '' -f "$host_key"
fi
chmod 0600 "$host_key"
chmod 0644 "$host_key.pub"

if ! grep -q '[^[:space:]]' "$ssh_dir/authorized_keys"; then
    echo "Patchwork SSH is up, but no client key is installed. Add a public key to $ssh_dir/authorized_keys." >&2
fi

/usr/sbin/sshd -t
exec /usr/sbin/sshd -D -e
