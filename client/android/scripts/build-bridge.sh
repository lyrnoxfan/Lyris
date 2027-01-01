#!/usr/bin/env bash
# Independent GPLv3 bridge executable (flow-metadata token adapter). Never link it into Lyris.
set -euo pipefail
cd "$(dirname "$0")/.."
commit=e95363ca969deee058742dfcd9bda5a88d2031c8
tree=f906890d8b69fb779162342387079706fb56f472
export ANDROID_NDK_HOME=${LYRIS_NDK_HOME:-"${ANDROID_HOME:?}/ndk/29.0.14206865"}
mkdir -p build/bridge
out=$PWD/build/bridge
work=$(mktemp -d "$out/tmp.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
repo=${LYRIS_BRIDGE_REPO:-"$work/upstream"}
if [[ -z ${LYRIS_BRIDGE_REPO:-} ]]; then
    git init -q "$repo"
    git -C "$repo" fetch -q --depth 1 https://github.com/Asterisk4Magisk/bpf2socks.git "$commit"
fi
test "$(git -C "$repo" rev-parse "$commit^{tree}")" = "$tree"
mkdir "$work/bpf2socks"
git -C "$repo" archive "$commit" | tar -x -C "$work/bpf2socks"
cd "$work/bpf2socks"
# Keep the bridge's loopback filters distinct from other installations.
for file in shared/tc_udp6_recovery.h bpf/tc/object.c bpf/tc/udp6_recovery.c; do
    sed -i '1i// Modified for Lyris 0.3.2 in 2026 to isolate TC filter ownership.' "$file"
    sed -i 's/b2s_u6_/lyr_u6_/g;s/31998U/31997U/g;s/0xb205U/0x1a75U/g' "$file"
done
python3 - <<'PY'
from pathlib import Path
p = Path("bridge/udp/dns/relay.c")
src = p.read_text()
start_anchor = "static int ensure_dns_raw_reply_socket(struct bpf2socks_udp_state *state, int family) {"
end_anchor = "void bpf2socks_udp_dns_handle_upstream("
assert src.count(start_anchor) == 1 and src.count(end_anchor) == 1, "unexpected bpf2socks dns/relay.c layout"
replacement = r'''#include <poll.h>

/* Lyris: deliver flow-metadata DNS replies from the local listener with IP_PKTINFO
 * (token source IP, bridgePort source port). Upstream sent unconnected DNS
 * replies through a raw socket spoofing original_dst toward loopback clients,
 * where martian/rp_filter rules can drop them. The connected branch already
 * used this listener path; keep both on it and retry the transient send
 * failures that the batch helper cannot queue without a real UDP session. */
static int send_dns_response_to_client(
    struct bpf2socks_udp_state *state,
    struct bpf2socks_bridge_worker *worker,
    struct bpf2socks_dns_transaction *tx,
    const struct bpf2socks_udp_rx_msg *message) {
    if (state == NULL || worker == NULL || tx == NULL || message == NULL) {
        errno = EINVAL;
        return -1;
    }
    struct bpf2socks_udp_client_session session;
    memset(&session, 0, sizeof(session));
    session.used = true;
    session.client_addr = tx->client_addr;
    session.client_addr_len = tx->client_addr_len;
    session.tcp_fd = -1;
    session.udp_fd = -1;

    struct bpf2socks_udp_reply_binding binding;
    memset(&binding, 0, sizeof(binding));
    binding.used = true;
    binding.original_dst = tx->original_dst;
    binding.connected_udp_token = tx->connected_udp_token;
    binding.reply_fd = -1;
    binding.reply_raw = false;
    binding.owner = &session;
    memcpy(binding.token_addr, tx->token_addr, tx->token_family == AF_INET6 ? 16U : 4U);

    int reply_listener_fd = session.client_addr.ss_family == AF_INET6
        ? worker->udp6_listener_fd : worker->udp4_listener_fd;
    if (reply_listener_fd < 0) {
        reply_listener_fd = session.client_addr.ss_family == AF_INET6
            ? worker->udp4_listener_fd : worker->udp6_listener_fd;
    }
    if (reply_listener_fd < 0) {
        errno = EBADF;
        return -1;
    }

    for (unsigned int attempt = 0U; attempt < 4U; ++attempt) {
        struct bpf2socks_udp_downlink_batch batch;
        bpf2socks_udp_downlink_batch_init(&batch);
        if (bpf2socks_udp_downlink_batch_queue(NULL, &batch, worker, &session, &binding, message, reply_listener_fd, true) < 0) {
            return -1;
        }
        if (bpf2socks_udp_downlink_batch_flush(NULL, &batch, worker) == 0) return 0;
        int saved = errno;
        if (saved != EAGAIN && saved != EWOULDBLOCK && saved != ENOBUFS && saved != EINTR) {
            errno = saved;
            return -1;
        }
        struct pollfd pfd = {.fd = reply_listener_fd, .events = POLLOUT, .revents = 0};
        (void)poll(&pfd, 1, 2);
        errno = saved;
    }
    errno = EAGAIN;
    return -1;
}

'''
s0, e0 = src.index(start_anchor), src.index(end_anchor)
p.write_text(src[:s0] + replacement + src[e0:])
PY
cat > LYRIS.txt <<INFO
bpf2socks https://github.com/Asterisk4Magisk/bpf2socks commit $commit
This separate executable is GPLv3. See LICENSE. Lyris changes: TC filter identifiers and loopback IP_PKTINFO DNS replies with bounded transient-send retries.
Build on Linux with Android NDK r29 and ANDROID_NDK_HOME set.
make android ABI=arm64-v8a ANDROID_API=29 ANDROID_LDFLAGS=-Wl,-z,max-page-size=16384
Output is build/android/arm64-v8a/libbpf2socks.so. Run separately as described in README.md.
INFO
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -czf "$out/bpf2socks-source.tar.gz" -C "$work" bpf2socks
make -j4 android ABI=arm64-v8a ANDROID_API=29 ANDROID_LDFLAGS=-Wl,-z,max-page-size=16384
install -m755 build/android/arm64-v8a/libbpf2socks.so "$out/"
