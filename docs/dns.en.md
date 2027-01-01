# DNS configuration and diagnostics

[中文](dns.md) · [Routing](routing.en.md)

In ordinary mode the optional client `dns_listen` endpoint serves UDP and TCP on loopback. Transparent mode closes this separate listener and sends ordinary port 53 traffic through the guard to the same engine. With the entire `dns` field omitted, a proxy client sends an authenticated Lyris stream through relays to the exit. Direct mode, node-free local rules and the exit use the system resolver. In `mainland` mode DNS defaults to the tunnel, including names selected for direct connections. Merge this fragment into an existing node profile.

```json
{
  "dns_listen":"127.0.0.1:1053",
  "dns":{
    "servers":[
      {"tag":"exit","address":"lyris://proxy"},
      {"tag":"lan","address":"system"}
    ],
    "default":["exit"],
    "strategy":"auto",
    "cache_capacity":512,
    "timeout_ms":15000,
    "fake_ip":{"capacity":8192,"ttl":60,"grace":300},
    "rules":[{"suffix":"home.arpa","servers":["lan"],"fake_ip":false}]
  }
}
```

This example discloses queries for `home.arpa` and its subdomains to the local resolver. Connection routing is independent. Remove the exception to keep queries on the exit path. Specify explicit servers and defaults when customizing DNS.

## Upstreams and selection

| Address example | Behavior |
| --- | --- |
| `lyris://proxy` | Query through candidate nodes in client order. Use `lyris://node-name` to pin a node. |
| `system` | On Linux, use up to three numeric nameservers from `/etc/resolv.conf` over UDP with TCP retry. For localhost, missing servers or Android, use getaddrinfo for A and AAAA only and synthesize TTL 0. |
| `udp://192.0.2.1:53` | Direct UDP. Retry over TCP at the same endpoint on truncation or transport failure. After one third of the timeout (at most 500 ms), start TCP alongside a pending UDP query. Both share the original deadline. |
| `tcp://[2001:db8::1]:53` | Direct TCP using a two-byte length prefix. |
| `tls://resolver.example:853` | Direct DoT using TLS 1.3 with hostname verification. |
| `https://resolver.example/dns-query` | Direct DoH POST. Redirects and environment proxies are disabled. Status, media type and size are checked. |

Replace documentation addresses with actual authorized resolvers. Use numeric addresses for plain DNS. Named TLS and HTTPS resolvers require a numeric `bootstrap` in the same object, e.g. `{"tag":"office","address":"tls://resolver.example","bootstrap":"192.0.2.1"}`. The URL hostname remains the authentication identity. WebPKI roots are the default. An optional single PEM trust anchor in `ca_pem` replaces those roots. On clients, an optional `via` field (such as `"via":"proxy"` or a node name) tunnels `udp://`, `tcp://`, `tls://`, or `https://` resolvers through the proxy (`udp://` uses RFC 1035 TCP framing over the tunnel; `via` is rejected on server profiles). For DoH from the exit, you may also configure HTTPS at the exit and use `lyris://proxy` on the client.

The first matching label-boundary suffix wins. Use ASCII A-labels, with case and terminal root dots ignored. A rule without `servers` inherits the default group. An omitted `default` selects only the first server. Up to eight candidates per group are tried in order on timeouts, certificate failures, SERVFAIL, mismatched questions or IDs. Valid NXDOMAIN and empty success are final. Exhaustion yields SERVFAIL. Every configured fallback is a possible recipient of the query.

Supported strategies are `auto`, `ipv4_first`, `ipv6_first`, `ipv4_only`, and `ipv6_only`. Auto races A and AAAA and waits up to 75 ms for the remaining family after the first success. Preference modes query both in parallel and order their results. Dial resolution removes duplicates within each family and leaves room for another family among the first eight candidates when available. Single-family modes return empty success for the other question type. Address literals bypass these DNS preferences. Per-upstream timeout is 50 to 30000 ms. With implicit tunnel servers, proxy clients raise an omitted or 3000 ms timeout to 15000 ms. Explicit resolver lists, direct mode and system DNS default to 3000 ms. The caller may impose a shorter total deadline.

For server exits and direct client connections, the 75 ms grace period in `auto` only limits the extra wait before dialing. The other lookup continues and its addresses can join the race until a socket opens. The first successful socket cancels outstanding attempts. Opening a UDP socket does not confirm reply delivery. Update the exit that resolves the destination when using a proxy.

## Cache, addresses and privacy

- Cache capacity ranges from zero to 8192 entries. Zero disables storage. Responses larger than 8192 bytes are excluded. Keys separate names, types, RD, CD, DO, original resolver paths and network generations. Hits restore the caller ID and age TTLs. Positive lifetime is the shortest record TTL capped at a day. Negative lifetime is limited by the SOA TTL, SOA MINIMUM and one hour. A network change clears the cache and idle HTTP pool and signals outstanding queries to stop waiting. `Dns::associations` returns cached direct name-to-IP observations for diagnostics. Several names may share an IP.
- Concurrent identical requests share one complete upstream attempt sequence, including failures, zero-TTL answers and requests with caching disabled. Ineligible results are shared only between callers already waiting. At most 256 requests can wait per engine. Cache hits consume no waiting slots.
- When dialing requires additional CNAME queries, the core follows the originating DNS path throughout the chain to avoid accidentally disclosing aliases to the system resolver. Independent queries made by applications are routed separately. Packets already sent cannot be recalled, and work inside the OS resolver may outlive a network change.
- Omit `fake_ip` to use real addresses. Enable it only when the same client handles DNS and application connections. A and AAAA answers are issued after both mapping directions have been installed under a lock. Empty HTTPS and SVCB responses suppress address hints. Other types use the configured path. The reserved ranges are `198.18.0.0/15` and `2001:2::/48`. Unknown and expired addresses in them are rejected. Reverse queries for those pools receive empty local success. A real upstream answer carrying A or AAAA records in those ranges is rejected to avoid aliasing a live lease. Both TCP and UDP restore the domain before routing. Direct dials resolve real addresses separately.
- Capacity is 1 to 65536, TTL is 1 to 3600 seconds, and grace is 30 to 86400 seconds. Repeated queries or reverse lookups extend a lease. Exhaustion yields SERVFAIL. Network changes and reloads with identical pool parameters preserve leases. Process restarts discard mappings, while a browser might retain stale addresses. To recover, disable synthetic responses, refresh the application's resolver cache and reconnect. Leave system firewall rules intact.
- Only a single IN question is accepted. ECS, cookies and other EDNS options are stripped, retaining the DO request. There is no local DNSSEC validation. Responses have AD cleared. FakeIP synthesis conflicts with strict DNSSEC validation.
- Keep resolver and bootstrap paths independent from the local listener. A direct listener reference is checked at startup. Indirect recursion through a forwarder, OS routing or Android netd requires environment-specific checks. Android Private DNS and in-app DoH can hide questions from port 53 capture. Keep platform privacy and certificate controls enabled.

## Verification

```sh
lyris check client.json
lyris route client.json www.example.org 443 tcp
lyris dns client.json www.example.org
dig @127.0.0.1 -p 1053 www.example.org A
dig @127.0.0.1 -p 1053 www.example.org AAAA +tcp
```

The route command reports candidate paths. The DNS command resolves real addresses. The last two commands require the listener. For a first-visit TLS failure, compare cold and warm caches, A and AAAA, TCP and UDP DNS, FakeIP on and off, and pre-switch versus post-switch observations. Record response codes, TTLs, mapping, outbound and timing before assigning a cause.
