# Linux deployment and operations

[中文](deploy.md) · [DNS](dns.en.md) · [Routing](routing.en.md)

Choose either a system service or a container for a given TCP and UDP listener. This example uses unprivileged port 4433. Limit access to authorized networks and keep the default private-network and metadata restrictions. Replace `proxy.example.org` with the intended reachable address and certificate identity.

## One-time provisioning

Use a locally built executable or verify its SHA-256 against a trusted source. Run from the repository root. A local `cargo build --release --locked --bin lyris` produces `target/release/lyris`. Match the Linux CPU architecture and check libc compatibility.

```sh
umask 077
bin="$PWD/target/release/lyris"
admin="$HOME/lyris-authority"
"$bin" init --dir "$admin" --listen 0.0.0.0:4433 \
  --addr proxy.example.org:4433 --server-name proxy.example.org
"$bin" users add alice --dir "$admin"
"$bin" users list --dir "$admin"
(cd "$admin" && "$bin" check server.json --server)
```

The destination of `init` must be new. Keep an offline backup of `issuer.json` on the trusted management machine. The runtime needs only `server.json`, `users.json`, and a protected `invites/` directory. The server file contains its private key. Deliver only the individual `alice.json` profile to the client over a secure channel. Keep credential files at 0600, out of repositories, logs, public shares and container images. When managing remotely, transfer only the required runtime files and substitute their actual source paths below.

To run without a service manager, put runtime files under a dedicated unprivileged account, enter the runtime directory and run `lyris server server.json`. Relative paths for users and invites resolve from the working directory. Logs go to stderr.

## systemd

The installer uses a local executable and the unit from the same source tree. It creates a dedicated non-login `lyris` account, preserves existing configuration and rejects local modifications to managed binaries or units. An optional verified digest can be passed with `sudo env LYRIS_SHA256=verified_lowercase_digest ...`. Use the two configuration copies only on a fresh deployment.

```sh
sudo scripts/linux/install.sh "$bin"
sudo install -m 0600 -o lyris -g lyris "$admin/server.json" /etc/lyris/server.json
sudo install -m 0600 -o lyris -g lyris "$admin/users.json" /etc/lyris/users.json
sudo systemctl enable --now lyris.service
sudo systemctl status lyris.service
sudo journalctl -u lyris.service -n 50
```

The service runs a preflight check from `/etc/lyris` as the unprivileged service account. Filesystem writes are limited to the invitation directory and private temporary storage. It restarts on failure. Use systemd drop-ins for local changes to preserve the managed unit.

## Container and Compose

Build from the repository root. The Dockerfile pins the Debian 13 slim image digest and copies a verified local Linux executable. The default input is `target/release/lyris`. Other allowed values of `LYRIS_BINARY` include `dist/lyris-linux-amd64`, `dist/lyris-linux-arm64` and `target/debug/lyris` for local tests. Match image and binary architecture. With an internal listener on 4433, override the host port through `LYRIS_PORT`. Provision the externally reachable port in the client address.

```sh
export LYRIS_CONFIG_DIR="$HOME/lyris-runtime"
mkdir -m 0700 "$LYRIS_CONFIG_DIR"
mkdir -m 0700 "$LYRIS_CONFIG_DIR/invites"
install -m 0600 "$admin/server.json" "$admin/users.json" "$LYRIS_CONFIG_DIR/"
docker compose -f deploy/compose.yaml build
docker run --rm --network none --user 0:0 \
  --mount "type=bind,source=$LYRIS_CONFIG_DIR,target=/data" \
  --entrypoint /bin/chown lyris:local 65532:65532 \
  /data/server.json /data/users.json /data/invites
docker compose -f deploy/compose.yaml config --quiet
docker compose -f deploy/compose.yaml up -d --no-build
docker compose -f deploy/compose.yaml logs --tail 50
```

The one-time permission change uses the container namespace to support rootless Docker UID mapping. The service itself runs as UID 65532, with a read-only root filesystem and all capabilities dropped. Alternatively set `LYRIS_UID` and `LYRIS_GID` to nonzero IDs matching the private mounted files. Only the two read-only files and writable invitation directory are mounted. Atomic replacements on the host leave single-file mounts pointing at the previous inode. Verify ownership, then run `docker compose -f deploy/compose.yaml up -d --force-recreate --no-build`.

## Accounts, upgrades and recovery

- Use `lyris users rotate alice --dir "$admin"` to issue a new profile with a random filename suffix. Use `lyris users revoke alice --dir "$admin"` to revoke the identity. Securely synchronize the updated user list after either operation. Under systemd, stage it as a 0600 temporary file in the same directory with the correct service ownership, atomically rename it to `users.json`, and run `sudo systemctl reload lyris.service`. Verify the outcome in logs. Removing a credential disconnects existing sessions.
- `lyris users invite bob --dir "$admin"` issues a one-use URI valid for ten minutes. Disable terminal capture around this sensitive output. Synchronize the user list and transfer only the corresponding new grant into runtime `invites/` with 0600 permissions and service ownership. Never restore a consumed grant. Deliver the URI privately. A CLI recipient can use `lyris enroll -` to read from stdin and redirect stdout to a protected 0600 node file.
- `sudo systemctl kill -s USR1 lyris.service` requests a statistics snapshot. Rejected HUP reloads retain the last valid configuration. Changes to the listener or maximum connection count require a restart. Back up the existing binary, then run `sudo scripts/linux/update.sh /path/to/new/lyris` to upgrade and restart an active service. To roll back use the previous scripts and verified binary. Rebuild and recreate containers on upgrades.
- `sudo scripts/linux/uninstall.sh` disables the unit and removes verified managed files. The account and private configuration remain. For containers use `docker compose -f deploy/compose.yaml down` and keep the bind-mounted files private.
- `scripts/linux/test-install.sh target/debug/lyris` repeats installation, upgrade and removal under a temporary DESTDIR. It checks digest rejection, configuration preservation and permissions. When available, systemd-analyze verifies a copy pointing at the staged executable in user mode. The test does not start a host systemd service.
