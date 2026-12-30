# Linux deployment and operations

[HTTPS setup, registration policy, certificate renewal and transport values h2, h3, https](https.en.md)

[中文](deploy.md) · [DNS](dns.en.md) · [Routing](routing.en.md)

Choose either a system service or a container for a given TCP and UDP listener. This example uses unprivileged port 4433. Limit access to authorized networks and keep the default private-network and metadata restrictions. Replace `proxy.example.org` with the intended reachable address and certificate identity.

## Quick install

Use Bash and curl on an AMD64 or ARM64 Linux machine with systemd and root or sudo access. [Read the installer](../lyris.sh) before running it.

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh)
```

The first run queries ipify over HTTPS for the public address, trying IPv4 before IPv6. If this fails, the installer asks for an address. Behind NAT or with multiple addresses, supply your reachable host and port on the first run to skip external address discovery. Enter IPv6 without brackets. Allow TCP and UDP on your chosen port (1024–65535, default 4433). The script leaves the firewall unchanged.

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) install proxy.example.org 8443
```

The installer checks SHA-256 for the archive and its contents. Confirm the server address on Lyris 0.3.1 or later and redeem the `lyris://s/` link once within ten minutes. Disable terminal recording. Redirected output omits links. Rerun to replace a pending link without changing the enrolled key. Imported nodes default to TLS 1.3 over TCP. Edit individual nodes to select QUIC or Auto.

Version 0.3.0 servers already support TCP. Upgrade the server for short links. For older clients run `sudo /usr/local/bin/lyris node /var/lib/lyris/authority/nodes/phone.json` in a trusted terminal to get the full export containing a long-lived private key.

### Manage devices

Use the commands below in the same Bash session. For offline use replace the first line with `manage() { sudo bash lyris/lyris.sh "$@"; }`.

```bash
manage() { bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) "$@"; }
manage status           # Check service health
manage node tablet      # Issue or refresh a short link for the tablet
manage invite laptop    # Create a single-use invitation valid for ten minutes
manage list             # List authorized devices
```

Run `manage revoke tablet` to deny future connections from that device. Invited devices have no saved reusable profile to display. Upgrades preserve existing grants. Run `manage update` to install a new version, or `manage uninstall` to remove the service while preserving configuration and credentials.

Keep encrypted backups of the root-only authority and profiles in `/var/lib/lyris/authority` and the service configuration in `/etc/lyris`. Never send these directories to clients. To keep the authority offline, use the separate manual provisioning instructions below.

### Private repository

If GitHub returns 404, check repository access. For a private repository use an authenticated GitHub CLI with read access, or transfer the offline kit. Keep credentials out of URLs and command lines.

```bash
bash <(gh release download -R lyrnoxfan/Lyris -p lyris-offline.sh -O -)
```

### Offline install

Download [lyris-offline.sh](https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris-offline.sh), transfer it to the server and run `bash lyris-offline.sh`. It includes both CPU architectures. To skip IP discovery, run `bash lyris-offline.sh install proxy.example.org 4433` with your own hostname. Verify the file against the release `SHA256SUMS`. Management commands also work, for example `bash lyris-offline.sh node tablet`.

Alternatively, download the matching archive and its `.sha256` file from [Releases](https://github.com/lyrnoxfan/Lyris/releases/latest). Transfer both to one directory. For aarch64 use `arch=arm64`. Specifying the host avoids external IP queries.

```bash
arch=amd64
sha256sum -c "Lyris-linux-$arch.tar.gz.sha256" &&
tar -xzf "Lyris-linux-$arch.tar.gz" &&
sudo bash lyris/lyris.sh install proxy.example.org 4433
```

## Manual deployment

### One-time provisioning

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
