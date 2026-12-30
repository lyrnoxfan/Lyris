# Lyris Protocol 1 · implementation specification

[中文](protocol.md) · [Datagram coding](fec.en.md) · [Independent client](../tests/interop.py) · [Independent QUIC and FEC checks](../tests/quic_interop.py)

This document and the DATAGRAM specification describe the v1 format in 0.3.2. See [HTTPS](https.en.md) for the separate HTTP transport. A deployment consists of trusted relays. Each hop terminates TLS and can see the destination and clear proxy payload. Application TLS remains between the application and destination. Do not use a relay you do not trust.

## Establishing a connection

Use QUIC v1 (RFC 9000/9001/9002) with RFC 9221 DATAGRAM, or TLS 1.3 (RFC 8446) directly over TCP on the same numeric port. ALPN is the seven ASCII octets `lyris/1`. Offer only this ALPN for forwarding. A peer must reject a missing or different selection. The compatibility transport uses one TLS connection per logical operation. The QUIC transport multiplexes operations. Neither transport uses HTTP framing. Do not send early data. Automatic transport fallback may try TCP after QUIC path timeout, before an operation starts. Never relax certificate checks.

The client trusts the supplied public CA certificate and verifies time, purpose and the configured DNS name or IP subject alternative name independently of the dial address. Send the leaf client certificate in the TLS handshake. The server verifies it against its CA for client authentication and requires the unpadded base64url SHA-256 digest of the complete leaf DER in its account registry. TLS proves possession. Default provisioning uses ECDSA P-256, SHA-256, PKCS#8 private keys and X.509 DER certificates. No credential field is sent inside proxy requests.

## Framing and state machine

All lengths are unsigned 32-bit big endian and exclude the four-byte prefix. A control frame is a length followed by a UTF-8 JSON object of at most 4096 bytes. Numbers are unsigned integers, including 64-bit IDs which require lossless parsing. Keys are case sensitive. Send no unknown or duplicate request fields. Field order and ASCII whitespace are insignificant. A malformed or truncated message terminates the stream. Implementations must check a length before allocation. A frame called binary below uses the same prefix followed by opaque bytes.

1. Wait for TLS authentication. The client opens the first bidirectional QUIC stream (ID 0), or uses the TCP connection. Send one HELLO. QUIC may pipeline the first operation header on stream 4. The server must process HELLO on stream 0 first. TCP may pipeline a single operation header immediately after HELLO. Validate both replies in order before forwarding any payload.
2. A QUIC HELLO is `{"op":"hello","version":1,"datagram":true}`. A TCP HELLO sets `datagram` to false. A successful response is `{"code":0,"datagram":true}` for QUIC or the equivalent with false for TCP. Version or transport capability mismatch closes setup. A QUIC client can repeat HELLO on a new bidirectional stream to check a rebound path.
3. For each operation open a new client-initiated bidirectional QUIC stream, or continue immediately after the TCP HELLO frame. Send one request and await one success response before sending application bytes. No server-created streams are needed.
4. Every reply includes a boolean `datagram` and a u16 `code`. Zero permits transfer, 2 rejects an operation or an exhausted hop limit, 3 rejects a destination or failed dial. An unrecognized nonzero code is terminal. Absence of a reply, reset or EOF during setup fails that operation. Authentication, resource or parsing failures may abort without a reply. A client must not retry a failed operation by silently connecting directly.
5. Close each completed stream. A QUIC connection may stay open for additional operations. Idle limits, flow control, keepalive, ACKs, integrity and congestion control are transport functions. The supplied setup deadline is 10 s; UDP associations idle out after 120 s. A lost connection invalidates all associated streams and IDs. Reconnect and reauthenticate for new operations. Do not replay application bytes after an interrupted operation.

## Operations

| Request | Transfer after success |
|---|---|
| `{"op":"tcp","target":{"host":"example.org","port":443},"hops":0}` | Unframed bytes in each direction. FIN half-closes one direction. Continue reading the reverse direction until FIN or error. |
| `{"op":"udp","target":{"host":"203.0.113.7","port":53},"id":42,"hops":0}` | One fixed target. QUIC uses an association stream kept open for lifetime only and DATAGRAM for data. TCP carries successive binary frames, each containing one UDP payload. |
| `{"op":"dns","hops":0}` | One binary DNS wire query followed by one binary DNS wire reply, at most 4096 bytes for the query and 65,535 bytes for the reply. No inner DNS-over-TCP length prefix. |

A target port is 1–65535. Use plain IPv4, unbracketed IPv6 or an ASCII DNS name, with nonempty labels up to 63 bytes and total length up to 253. Convert internationalized domains to A-labels before sending. The implementation accepts letters, digits, hyphen and underscore in labels. Strip an optional final dot for comparisons. A relay increments u8 `hops` once per forward. Values of 8 or more are rejected. The client cannot select an arbitrary next-hop address. An administrator provisions each relay's `next` as a separate authorized client identity for the following server. Each hop resolves only its own endpoint. The final server resolves the target and checks the selected IP addresses before dialing. Published examples use reserved documentation addresses which default egress policy can reject.

UDP association IDs are independent random u64 values unique among live associations on that connection. The server must register the ID before sending the successful reply. Maximum application payload is 65,507 bytes. QUIC logical messages are the 8-byte big-endian ID plus the raw UDP payload. Encode and fragment as specified in [fec.en.md](fec.en.md). Every receiver implements all three fragment types regardless of its own transmit preset. Unknown associations and malformed DATAGRAMs are dropped. The server sends replies using the same ID. End the association by closing its stream. No reliable fallback is used within a live QUIC association.

## Enrollment and interoperability

Provision a client out of band or issue a single-use invite. Base64url fields use RFC 4648 section 5 without padding. `lyris://enroll/` is followed by a base64url UTF-8 JSON object with string fields `name,addr,server_name,ca,token`. Trust the sender of this URI as the authority for the node. Validate the server as above using TCP and ALPN `lyris-enroll/1`. No client certificate is needed on this separate service. Send only the token as one binary frame (43 ASCII bytes, 32 random bytes encoded). The server reserves the grant by atomic rename, consumes it, checks its 600-second lifetime and verifies current account authorization. Failures close the connection. Success returns one length-prefixed JSON node, limited to 8192 bytes by clients. Match all public fields against the invite. A lost response requires a fresh grant. This operation cannot open a proxy stream.

A device export uses `lyris://v1/` plus base64url of node JSON. A node contains `name,addr,server_name,ca,cert,key,transport`. The last field defaults to `quic` and may be `tcp` or `auto`. CA and leaf cert are public DER, key is sensitive PKCS#8 DER, all encoded separately. This export permits account impersonation. Prefer an invite per device. Never include the CA signing key or the server private key.

Versions use different ALPN strings. V1 requires both the version field and matching transport capability. Add incompatible requests under a future version. Ignore additional reply fields, reject unknown operations and never infer another protocol from unauthenticated content.

The exact TCP HELLO below can be reproduced with `json.dumps(obj,separators=(",",":"))` and a 4-byte length. Run `python3 tests/e2e.py` for independent Python mTLS interoperability across stream and UDP operations, malformed frames and hop exhaustion.

`{"op":"hello","version":1,"datagram":false}`<br>
`0000002b7b226f70223a2268656c6c6f222c2276657273696f6e223a312c22646174616772616d223a66616c73657d`

`{"code":0,"datagram":false}`<br>
`0000001b7b22636f6465223a302c22646174616772616d223a66616c73657d`

### Client-managed chains since 0.2

Store two to four distinct node names. Connect and complete HELLO at the first node using its configured transport. For each subsequent node send TCP to the current peer with the next address as target and hops starting at zero, incrementing at each layer. After a successful reply, establish fresh mutual TLS 1.3 inside that byte stream. Verify the next peer's CA, name, client credential and ALPN independently and exchange HELLO with datagram=false. The final TCP, UDP or DNS request carries chain length minus one as hops. UDP uses length-framed streams. No private credential is transferred to the preceding hop. Abort on failure without fallback to another node or a direct route.

These are composed protocol 1 operations. Intermediate nodes must permit TCP to their successor. All nodes after entry need a TLS/TCP listener. Use standalone servers without extra next settings to avoid additional forwarding and depth limits. TCP nesting, head-of-line blocking and traffic metadata remain relevant.

## Compact enrollment since 0.3.1

The format is `lyris://s/host:port/issuer-pin/token`. Bracket IPv6 addresses. Use the host as the TLS verification name. Encode the SHA-256 of the issuer certificate DER and the random 32-byte token separately as unpadded, canonical base64url (43 characters each). Obtain the link over a trusted channel. Preview the destination before contacting it.

Use the existing TCP enrollment ALPN over TLS 1.3. The server includes its single public issuer certificate after the leaf. Check the pin, then use this CA to validate the full chain, purpose, time, hostname and handshake signature before sending the token. Confirm ALPN. Token redemption and the response are the same as legacy enrollment. Check that the returned issuer hash, address and TLS identity match the link. Refreshing a link preserves the existing client certificate. The initial transport is tcp. DNS SNI uses the actual verified name. IP literals omit SNI. Traffic remains identifiable.
