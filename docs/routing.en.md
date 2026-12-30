# Routing and connection diagnostics

[中文](routing.md) · [DNS](dns.en.md)

The default client mode `proxy` and its alias `global` force proxying. Mode `direct` forces direct connections. Modes `rule` and `rules` apply the first matching entry in array order and default to proxy. Merge this fragment into a configured client profile.

```json
{
  "mode":"rule",
  "packages":{"10234":"org.example.app"},
  "rules":[
    {"name":"deny","suffix":"invalid.test","outbound":"block"},
    {"name":"private addresses","lan":true,"outbound":"direct"},
    {"name":"local DNS zone","suffix":"home.arpa","outbound":"direct"},
    {"name":"work app","inbound":"tproxy","package":"org.example.app",
     "any":[{"port":[443,445]},{"port":8443}],"outbound":"proxy"}
  ]
}
```

- Each top-level rule needs an `outbound` of `proxy`, `direct`, `block`, a configured Lyris node name or an `upstreams` name. Proxy failure does not activate direct dialing. HTTP upstreams support TCP only. The proxy pool tries configured nodes in order. Selecting a specific name pins the candidate.
- Fields are conjunctive. `all` requires every child to match, nonempty `any` requires at least one, and `not` negates one nested condition. Nested conditions have no outbound. A top-level rule without conditions is a catch-all, so put it last. For an application allowlist, route selected UIDs to proxy and add a direct catch-all. Ordinary inbounds without a UID also take that path. Root interception rejects unidentified flows if any active rule depends on a UID or package. Use a block catch-all where leaks are unacceptable.
- Name conditions are `domain`, `suffix` and `keyword`. Use ASCII or IDNA A-labels. Matching ignores case and the terminal root dot. Suffixes respect label boundaries. Address conditions are `ip`, `cidr`, `lan` and `geoip`. IPv4-mapped addresses and mapped CIDRs with prefixes of 96 or longer normalize to IPv4. LAN includes RFC 1918, IPv6 ULA, link-local and loopback. The router makes no DNS queries to test IP conditions on a domain. FakeIP is restored to a domain before matching.
- `port` accepts 1 through 65535 or an inclusive pair. `network` is `tcp` or `udp`. Client inbounds are `socks5`, `http` and `tproxy`. The default `protocol` is the observed inbound protocol. No TLS inference is made from a port number. The extended `Router::explain_with` API accepts an externally identified protocol and a previous outbound tag `via`. Initial client routing has no previous outbound, so a `via` condition cannot match there.
- `uid` matches an observed Android UID. `package` uses the client `packages` mapping. Replace the example UID and recheck it after reinstalling an app or changing work profiles. A missing UID cannot satisfy a positive app condition. Packages sharing a UID cannot be distinguished solely by that UID.

## Direct connections for mainland China

Set `"mode":"mainland"` in a client profile with at least one node. Custom rules still run first in array order, including explicit blocks. A catch-all overrides built-in classification. For unmatched names, only `geosite:cn` matches go direct, with `geolocation-!cn` suffix, exact and regular-expression exclusions taking priority. IP literals use `geoip:cn` BGP-announced IPv4 and IPv6 prefixes. Other destinations use the proxy. Classifying a hostname performs no local DNS lookup and does not reconsider the route based on a resolved address. Implicit DNS still runs through the exit. Hostname-based node bootstrap uses the OS resolver. Keep a separate `lan` rule if you want direct LAN access.

Install the complete offline [rules/mainland/](../rules/mainland/README.md) under the process working directory. The engine reads `domains.idx` and `networks.idx` on activation and checks both against SHA-256 values pinned at compile time. If either table is missing, damaged or mismatched, unmatched traffic uses the proxy and diagnostics report `mainland: data unavailable`. The default tables load once per process. Deploy updated tables together with the matching core and restart. These classifications can change over time and do not guarantee physical hosting location.

With an existing node profile, run `lyris route client.json www.baidu.com 443 tcp`, `lyris route client.json google.cn 443 tcp` and `lyris route client.json 2400:3200::1 443 udp`. For this release, without user overrides, expect direct, proxy and direct respectively.

## Local data files

Put authorized data files under `rules/` relative to the process working directory. Tags permit ASCII letters, digits, underscores and hyphens. Files are read at configuration load. Symlinks, traversal and unknown fields are rejected. The tree is limited to depth 12 and 32768 predicates. Verify file origins, digests and redistribution rights independently.

| Condition | Data file and format |
| --- | --- |
| `"geoip":"US"` | `rules/GeoIP.mmdb` up to 64 MiB. Compares country.iso_code from a Country or City database. |
| `"geosite":"office"` | `rules/office.txt` up to 8 MiB. One suffix per line, or `domain:example.org`, `full:host.example` and `keyword:internal`. Lines starting with # are comments. |
| `"rule_set":"work"` | `rules/work.json` up to 4 MiB. A JSON array of conditions matched as alternatives. Logical grouping is allowed. A rule file cannot include other rule files. |

Binary geosite.dat files are unsupported. Validate changes with `lyris check client.json`, then call `lyris reload control.sock` while keeping listener and control endpoints unchanged.

```sh
lyris route client.json www.example.org 443 tcp --inbound tproxy --uid 10234 --package org.example.app
lyris route client.json 2001:db8::1 443 udp --inbound socks5
```

Inspect the zero-based `rule_index`, `reason`, `outbound` and candidate `dns` path. The command evaluates explicit inputs. It cannot infer a live device UID or confirm that dialing succeeded.

For transparent inbound, a missing package mapping blocks the connection before matching if any active predicate requires a package. This also applies to negated conditions. UID-only policies require an observed UID. Prefer numeric UIDs where package visibility is restricted.
