# Configuration, CLI and local control

[HTTPS setup, registration policy, certificate renewal and transport values h2, h3, https](https.en.md)

[中文](config.md) · [Deployment](deploy.en.md) · [DNS](dns.en.md) · [Routing](routing.en.md) · [Transport presets](fec.en.md) · [JSON schemas and local example](../configs/README.md)

Lyris uses UTF-8 JSON. Server, client, standalone node and account registry files are distinct types. Core configuration rejects unknown fields and limits each input to 1 MiB. Use regular files with mode 0600. Files granting permissions to the group or other users are rejected. Relative paths resolve from the **process working directory**. The filename `-` reads stdin and makes the supplier responsible for protecting the input. Clients reading stdin cannot reload their configuration. Logs use stderr with a default filter of `lyris=info`. Set `RUST_LOG=lyris=warn` to reduce detail.

## Local check and directory isolation

This example assumes `lyris` is on PATH and a fresh private directory is available. Run all steps in the same shell as an ordinary user. Each listener binds to loopback and private destination restrictions remain enabled. Choose unused ports if these are occupied.

```sh
set -eu
umask 077
work=$(mktemp -d "$HOME/lyris-local.XXXXXXXX")
cd "$work"
mkdir -m 0700 runtime runtime/invites device
lyris init --dir authority --listen 127.0.0.1:4433 \
  --addr 127.0.0.1:4433 --server-name localhost
lyris users add phone --dir authority
install -m 0600 authority/server.json authority/users.json runtime/
install -m 0600 authority/phone.json device/client.json
(cd runtime && lyris check server.json --server)
(cd device && lyris check client.json)
(cd runtime && exec lyris server server.json) &
server_pid=$!
```

After the server logs `server ready`, start the client. Wait for `client ready` before using the control socket.

```sh
(cd device && exec lyris client client.json) &
client_pid=$!
for attempt in 1 2 3 4 5; do
  if [ -S device/control.sock ]; then break; fi
  kill -0 "$client_pid"
  sleep 1
done
lyris status device/control.sock
lyris route device/client.json example.org 443 tcp --inbound socks5
lyris dns device/client.json localhost
```

| Directory | Access and contents |
| --- | --- |
| `authority/` | Issuing administrator only. Contains the offline CA key in `issuer.json`, the user registry, source configuration and newly provisioned client credentials. Encrypt backups. |
| `runtime/` | The service account needs read access to `server.json` and `users.json`, and write access to `invites/` if enrollment is enabled. Keep the signing key and client profiles elsewhere. |
| `device/` | Accessible only to the corresponding device owner. Stores the client profile, control socket and optional rule files. Status can include live destinations and should be handled privately. |

In production separate these roles across users or machines. Permissions in the example protect against other OS users. Processes running as the same account can access all three directories. The loopback SOCKS/HTTP proxy provides no local user authentication. Restrict local access on shared machines. Give concurrent client instances separate ports and socket paths.

## Field reference

### Client

| Field | Default | Meaning |
| --- | --- | --- |
| `listen` | `127.0.0.1:1080` | Numeric loopback address. The mixed listener accepts SOCKS5 CONNECT, UDP ASSOCIATE, HTTP/1.x CONNECT and absolute HTTP URLs. Use CONNECT for upgraded or chunked requests. |
| `dns_listen` | Disabled | Optional numeric loopback address serving both UDP and TCP. Generated user profiles select `127.0.0.1:1053`. |
| `control` | `control.sock` | Local Unix stream socket path. The parent directory must exist. |
| `nodes` | Empty array | Required in global proxy and mainland modes. Optional in direct mode and for local rules as described below. Order determines candidate selection. Names must be nonempty and unique. |
| `mode`, `rules` | `proxy`, empty array | Choose `direct`, `proxy` (alias `global`), first-match `rule` mode (alias `rules`) or `mainland`. The last applies custom rules before offline mainland classification. See [routing](routing.en.md). |
| `upstreams` | Empty object | Maps names to addresses such as `socks5://127.0.0.1:1081` or `http://127.0.0.1:8080`. Use numeric addresses and ports without credentials. HTTP upstreams carry TCP only. |
| `dns` | System in direct mode or without nodes, otherwise exit | See [DNS](dns.en.md). The system default timeout is 3000 ms. The implicit exit path defaults to 15000 ms. Node bootstrap uses OS resolution. A numeric address removes the bootstrap dependency. |
| `max_connections` | 256 | Concurrency limit from 1 to 65536. Changes require a restart. Start with the default and measure utilization on constrained devices. |
| `preset`, `custom` | `auto`, unset | QUIC settings shared with the server configuration. |
| `transparent`, `guard` | false, unset | Requires a separate guard socket path when enabled. Transparent mode receives traffic only through the guard and disables independent mixed and DNS listeners so local apps cannot bypass interception through those listeners. The flag alone does not install system interception rules. |
| `packages` | Empty object | Maps decimal UID strings to package names, e.g. `{"10234":"org.example.app"}`. |

In `rule` or `rules` mode with no nodes, each rule must target `direct` or `block`. End with an unconditional `{"outbound":"block"}`, optionally including a `name`. The [local example](../configs/loopback.json) denies the proxy's own port first, then allows only the literal addresses `127.0.0.1` and `::1`. Without nodes, DNS cannot reference a `lyris://` outbound.

### Nodes and servers

Each `nodes[]` entry, server `next`, input to `probe` and output from `enroll` share the same node type. Required fields are `name`, `addr`, `server_name`, `ca`, `cert` and `key`. Use `host:port` and bracket IPv6 literals. TLS verifies `server_name`. Credentials encode the DER trust anchor, device certificate and PKCS#8 device key in unpadded URL-safe Base64. Generate credentials through the CLI. Node and upstream names cannot collide with each other or with `proxy`, `direct` and `block`. Optional `transport` defaults to `quic`. Other values are `tcp` and `auto`. Auto can try TLS/TCP on QUIC path timeout. Certificate verification failures reject the connection.

| Server field | Meaning |
| --- | --- |
| `listen` | Required numeric address and port used for both TCP and UDP. The initialization command defaults to `0.0.0.0:4433`. |
| `ca`, `cert`, `key` | Required. The server uses its own certificate and key. The CA authenticates client identities. |
| `users` | Required path to a JSON object mapping usernames to client certificate SHA-256 digests. Initialization selects `users.json`. An empty registry accepts no users. |
| `invites` | Optional. Initialization selects `invites`. Omit or set to null to disable redemption. |
| `next` | Optional full node object. Issue a dedicated credential to the relay at the exit. TCP, UDP and DNS are forwarded together. Avoid duplicate nodes and cycles. Hop counts are bounded. |
| `allow_private` | Defaults to false. Restricts local, private, documentation and cloud metadata destinations. Limit the initialization switch `--allow-private` to a clearly scoped isolated test. |
| `dns` | Defaults to the system resolver. The exit requires real addresses and rejects FakeIP and `lyris://` resolver paths. |
| `max_connections` | Defaults to 256, valid from 1 to 65536. Changes to this limit or the listener require a restart. |
| `bytes_per_second` | Zero disables the limit. Otherwise a shared, per-account budget paces payload across both directions. Wire traffic also includes headers, retransmissions and redundancy. |
| `preset`, `custom` | Same fields as on the client, controlling the local sender and window settings. |

Available presets include `auto`, `balanced`, `performance`, `low_latency`, `weak_network`, `power_saving` and `custom`. Only the last accepts and requires a `custom` object. Merge the following fragment into either endpoint. See [FEC](fec.en.md) for ranges, repair budget and limits.

```json
{
  "preset":"custom",
  "custom":{
    "mode":"adaptive","cc":"cubic",
    "data_shards":8,"parity_shards":2,"max_extra_percent":30,
    "window_mib":8,"keepalive_secs":20,"datagram_buffer_kib":256
  }
}
```

## Enrollment, export and administration

Continue in the **fresh local example** above with no other pending invitations. Usernames are 1 to 64 ASCII letters, digits, underscores or hyphens. Avoid reserved outbound names and existing administrative filenames.

```sh
lyris users list --dir authority
lyris users invite tablet --dir authority > device/tablet.invite
set -- authority/invites/*
test "$#" -eq 1
test -f "$1"
mv -- "$1" runtime/invites/
install -m 0600 authority/users.json runtime/users.new
mv runtime/users.new runtime/users.json
kill -HUP "$server_pid"
```

Confirm in the log that the replacement configuration was accepted. Redeem within ten minutes of issuance. Transfer invitations to other devices over a secure channel and keep URIs out of command arguments, shell history and public logs. A redeemed grant cannot be reused.

```sh
lyris enroll - < device/tablet.invite > device/tablet.node.json
lyris probe device/tablet.node.json
lyris node device/client.json --qr device/phone.svg
```

`probe` takes a standalone node file and establishes an authenticated connection. Its `rtt_ms` measures elapsed connection and handshake time. The output of `enroll` can be inserted as one object in a client's `nodes` array. For a complete client profile with exactly one node, `lyris node FILE` prints a `lyris://v1/` URI. Use `--qr` to create a new private SVG instead. Both formats contain the device key. Keep them separate from single-use `lyris://enroll/` grants.

`lyris users rotate phone --dir authority` generates a new profile with a random filename suffix. `lyris users revoke phone --dir authority` removes the authorization. Synchronize the registry and reload the runtime after each change. The server accepts HUP for reload, USR1 for statistics and TERM or Ctrl+C for shutdown. Run `lyris --help` or `lyris COMMAND --help` for the installed syntax.

For QR enrollment, use `lyris users invite alice --dir authority --qr invite.svg` to create a private SVG and keep the token off stdout. This issues a new grant. Synchronize its invitation file and the registry as above. Share only with the intended device and dispose of the code after redemption or expiry.

### Renew the server certificate

Use a private working directory on the issuing machine. Keep `authority/server.json` synchronized with production, including relay settings, bandwidth and private network restrictions. Run the check from the authority directory to resolve relative paths such as `users.json`.

```sh
lyris renew-server --dir authority --out server-new.json
(cd authority && lyris check ../server-new.json --server)
```

The same CA issues a fresh key pair and certificate for the original server name. The certificate expires 365 days after issuance. Other settings come from `authority/server.json`. The command rejects an existing output file. Review the result and securely transfer it to the runtime directory. Replace the active configuration atomically with private permissions, send HUP and verify a new handshake. Changes made only in the runtime directory require manual reconciliation. Keep the CA key offline.

## Local control API

The client exposes a Unix stream socket with mode 0600 and checks the peer UID in both directions. Send one newline-terminated command per connection and read a single JSON response through EOF. Requests are capped at 64 bytes. Errors include `error`. The CLI wrapper is `lyris COMMAND device/control.sock`.

| Command | Result and limits |
| --- | --- |
| `status` | Returns `version`, `rss_kib`, cumulative `cpu_ms`, seconds of `uptime`, byte counters `tx` and `rx`, `active`, `rtt_ms`, `lost_packets`, `recovered`, `transparent` and up to 512 `connections`. A zero before any transport sample is unavailable data. |
| `network` | Requests a new network generation and connection checks. Acknowledgement does not establish migration success. |
| `reload` | Re-reads the original file. Changing listeners, control paths, interception mode or the concurrency limit requires a restart. Transparent mode also requires a restart when adding the first UID-dependent predicate or removing the last one. Existing connections can retain the previous configuration. |
| `stop` | Requests client shutdown and returns `{"ok":true}` on acceptance. |

In `status`, `active` counts all tracked flows and `connections` lists up to 512. Each entry includes `id`, `target`, `network`, `outbound`, `peer`, `rule`, `uid`, `inbound`, `tx`, `rx` and `age_ms`. Peer, rule and UID can be null. Keep the output private because `target` contains actual destinations.

`send_drops` counts timeouts while waiting to send QUIC datagrams. `queue_drops` counts datagrams rejected by local bounded queues. `lost_packets` samples QUIC path losses and `recovered` counts source shards reconstructed by FEC. These counters use different units, so dividing the two does not yield a recovery rate.

On an authorized device with an independent recovery path, Android uses the [independent supervisor](daemon.en.md) with `lyris daemon ABSOLUTE_GUARD_SOCKET APP_UID` and a profile on stdin. Default capture covers local apps and exempts root and Lyris itself. Existing CLI integrations can use `lyris guard ABSOLUTE_SOCKET APP_UID` with a separately started core and legacy UID arguments. `--lan` permits LAN bypass. Android requires both address families. For emergency recovery run the same binary as root with `lyris recover APP_UID`. It targets the managed rules for that UID. Keep manual rule testing confined to isolated devices.

When finished, stop both local processes from the original shell and protect or securely retire the temporary credentials.

```sh
lyris stop device/control.sock
wait "$client_pid"
kill -TERM "$server_pid"
wait "$server_pid"
```

In `status`, `queue_drops` counts drops when inserting received QUIC or local SOCKS datagrams into bounded queues. `send_drops` counts waits for QUIC send space that timed out. These differ from path loss. They exclude queues inside the separate privileged guard. Byte counters track application payload accepted for forwarding and cannot establish UDP delivery. Changing the server's `bytes_per_second` terminates existing sessions so the same account cannot use two independent budgets.
