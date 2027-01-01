# HTTPS for a domain you control

[中文](https.md) · [Base protocol](protocol.en.md) · [Installer](../lyris.sh)

An upgrade preserves existing v1 nodes, keys and ports. Use a separate fresh installation for the HTTPS transport. A listener supports one protocol family. The new entry point serves a small website and multiplexes authenticated operations on a single HTTP/2 or HTTP/3 connection per peer. A chain may use HTTPS at its first hop only. Other hops still authenticate using v1 over TLS/TCP.

## One-click install

Use a Linux host with systemd, Python 3 and free TCP/UDP port 443 (plus TCP 80 for automatic Let's Encrypt issuance). Point the domain's A record at this host. The installer binds IPv4, so avoid a dangling AAAA record.

```bash
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) https node.example.org
```

Or run the bare installer interactively and select option `2) HTTPS V2`. The script detects existing Certbot or `acme.sh` certificates, or installs `certbot` to request an ECDSA certificate automatically (installing a `/etc/letsencrypt/renewal-hooks/deploy/lyris-renew.sh` hook for automatic reload), and generates a clean standalone static HTML homepage if `/var/www/html/index.html` is absent. You may also supply explicit paths:

```bash
# Existing cert + auto-generated static homepage
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) https node.example.org /etc/ssl/site/fullchain.pem /etc/ssl/site/privkey.pem

# Existing cert + custom standalone HTML homepage (1–32768 bytes, UTF-8, inline assets)
bash <(curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/latest/download/lyris.sh) https node.example.org /etc/ssl/site/fullchain.pem /etc/ssl/site/privkey.pem /var/www/html/index.html
```

It validates the key pair and certificate name and grants the dedicated service only `CAP_NET_BIND_SERVICE` for port 443. Clients verify trust, name, validity and handshake signatures. Check the page with a browser and import the displayed `lyris://w/` link once within ten minutes using Android 0.3.2 or later.

The default transport after import is h2. Edit the node to choose h3 or https. The latter tries H2 only on an H3 connect timeout. Certificate failure never enables fallback. Test before revoking old credentials. H2 can block unrelated requests during TCP loss recovery. H3 uses separate reliable streams. Only native v1 QUIC offers Lyris DATAGRAM and FEC.

## Operations

```bash
curl -fsSL https://github.com/lyrnoxfan/Lyris/releases/download/v0.4.12/lyris.sh -o lyris.sh
sudo bash lyris.sh registration off
sudo bash lyris.sh registration window
sudo bash lyris.sh node tablet
sudo bash lyris.sh renew /etc/ssl/site/fullchain.pem /etc/ssl/site/privkey.pem
```

The default window admits enrollment while a valid grant exists. Off disables redemption without deleting unexpired grants or revoking installed clients. Open keeps v1 enrollment available but still requires a one-use token. HTTPS always requires a valid grant hint. Policy changes and revocation interrupt sessions, requiring fresh authentication. Automatic Certbot installs configure a deploy hook to reload renewed certificates; for custom certs run `renew` with the new paths.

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

Outer TLS 1.3 enforces strict SNI matching: the certificate is presented only when the ClientHello SNI matches the configured domain, so bare-IP scans and wrong-SNI probes fail the handshake without learning the domain or certificate. Offer h2 or http/1.1 over TCP and h3 over QUIC. Disable early data. GET and HEAD `/` serve the page, `/robots.txt` returns standard plain text, and `/favicon.ico` returns 204. HTTP/1.1 is static only and enforces the configured `Host` header. For H2/H3 use the configured host in `:authority`. POST bodies are binary and bidirectional. Wait for status 200 before writing. Missing routes, wrong hosts, and absent or invalid authorization hints return 404.

1. POST /session uses an Authorization value of Bearer, one space and the unpadded base64url SHA-256 digest of the device leaf DER. This hint selects an account. Authenticate inside the body using the v1 mutual TLS 1.3 handshake including private issuer, name, proof of possession and account validation. Send the 32-byte RFC 9266 exporter of the outer connection, label `EXPORTER-Channel-Binding`, empty context. The server checks equality in constant time, binds exactly one account and returns byte 0x02. Authenticate again on reconnect. TLS-terminating front ends and shared upstream connections break this binding.
2. POST /stream carries one v1 operation without HELLO. On authenticated connections 0.4.12 sends the operation immediately after the HTTP request headers. Wait for both HTTP 200 and a successful operation reply before using the v1 TCP framing for TCP, UDP or DNS. Never replay payload on failure. Version 0.4.12 allows two seconds for stream response headers on authenticated sessions. The server sends these before dialing. On a header timeout the client may retry the open once within the original nine-second budget, switching H3 to H2 or replacing silent H2 connections. A target dial may already have started. Application bytes are never replayed and broken TCP streams cannot be resumed.
3. POST /enroll uses H2. The link has the v1 compact format with prefix `lyris://w/`. Use the SHA-256 digest of the ASCII token as the Bearer hint, encoded as above. Follow v1 pinned enrollment inside the body before sending the raw token. Set the resulting local transport to h2.

Observers may see IP addresses, port, plaintext SNI, ALPN offers, handshake characteristics, packet sizes and timing. Visitors who know the domain can inspect the certificate and website. Public certificate logs may reveal names. No browser TLS fingerprint impersonation, traffic shaping, or carrier-network resistance claim is made.
