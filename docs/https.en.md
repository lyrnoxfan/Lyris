# HTTPS for a domain you control

[中文](https.md) · [Base protocol](protocol.en.md) · [Installer](../lyris.sh)

An upgrade preserves existing v1 nodes, keys and ports. Use a separate fresh installation for the HTTPS transport. A listener supports one protocol family. The new entry point serves a small website and multiplexes authenticated operations on a single HTTP/2 or HTTP/3 connection per peer. A chain may use HTTPS at its first hop only. Other hops still authenticate using v1 over TLS/TCP.

## Install

Use a Debian or Ubuntu host with systemd, Python 3 and a free TCP port 443. Allow UDP 443 for HTTP/3. Point the domain's A record at this host. The installer binds IPv4, so avoid a dangling AAAA record. Keep existing sites on their own addresses.

Supply a publicly trusted PEM chain, the matching unencrypted PEM key in a private file, and a standalone UTF-8 HTML page of 1–32768 bytes starting with a tag. Inline assets. Replace the name and absolute paths below.

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) https node.example.org /etc/ssl/site/fullchain.pem /etc/ssl/site/privkey.pem /var/www/html/index.html
```

With existing Certbot files, omit all three paths to read `/etc/letsencrypt/live/DOMAIN/{fullchain,privkey}.pem` and `/var/www/html/index.html`. The installer does not request certificates. It checks the key pair and name and grants the dedicated service only CAP_NET_BIND_SERVICE for port 443. Clients verify trust, name, validity and handshake signatures. Check the page with a browser. Import the displayed `lyris://w/` link once within ten minutes using Android 0.3.2 or later.

The default transport after import is h2. Edit the node to choose h3 or https. The latter tries H2 only on an H3 connect timeout. Certificate failure never enables fallback. Test before revoking old credentials. H2 can block unrelated requests during TCP loss recovery. H3 uses separate reliable streams. Only native v1 QUIC offers Lyris DATAGRAM and FEC.

## Operations

```bash
curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/download/v0.3.2/lyris.sh -o lyris.sh
sudo bash lyris.sh registration off
sudo bash lyris.sh registration window
sudo bash lyris.sh node tablet
sudo bash lyris.sh renew /etc/ssl/site/fullchain.pem /etc/ssl/site/privkey.pem
```

The default window admits enrollment while a valid grant exists. Off disables redemption without deleting unexpired grants or revoking installed clients. Open keeps v1 enrollment available but still requires a one-use token. HTTPS always requires a valid grant hint. Policy changes and revocation interrupt sessions, requiring fresh authentication. The installer copies certificate files. After renewal run renew with the new paths, or omit both for the Certbot locations. Verify the served certificate and service logs. Reapply the previous pair to roll back.

## Wire contract

Add these fields to server.json. Files resolve from the service working directory. Use distinct website, internal service and issuer keys. Keep them out of links.

```json
{
  "registration": "window",
  "web": {
    "domain": "node.example.org",
    "chain": "site.pem",
    "private_key": "site.key",
    "index": "index.html"
  }
}
```

Outer TLS 1.3 uses the actual domain for SNI. Offer h2 or http/1.1 over TCP and h3 over QUIC. Disable early data. GET and HEAD / serve the page. HTTP/1.1 is static only. For H2/H3 use the configured host in :authority. POST bodies are binary and bidirectional. Wait for status 200 before writing. Missing routes and absent or invalid authorization hints return 404.

1. POST /session uses an Authorization value of Bearer, one space and the unpadded base64url SHA-256 digest of the device leaf DER. This hint selects an account. Authenticate inside the body using the v1 mutual TLS 1.3 handshake including private issuer, name, proof of possession and account validation. Send the 32-byte RFC 9266 exporter of the outer connection, label `EXPORTER-Channel-Binding`, empty context. The server checks equality, binds exactly one account and returns byte 0x02. Authenticate again on reconnect. TLS-terminating front ends and shared upstream connections break this binding.
2. POST /stream carries one v1 operation without HELLO. After a successful reply use the v1 TCP framing for TCP, UDP or DNS. Never replay payload on failure.
3. POST /enroll uses H2. The link has the v1 compact format with prefix `lyris://w/`. Use the SHA-256 digest of the ASCII token as the Bearer hint, encoded as above. Follow v1 pinned enrollment inside the body before sending the raw token. Set the resulting local transport to h2.

Observers may see IP addresses, port, plaintext SNI, ALPN offers, handshake characteristics, packet sizes and timing. Visitors can inspect the certificate and website. Public certificate logs may reveal names. No browser impersonation, traffic shaping or carrier-network resistance claim is made.
