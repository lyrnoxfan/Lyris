#!/usr/bin/env bash
# Independent GPLv3 executable using standard SOCKS5. Never link it into Lyris.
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
cat > LYRIS.txt <<INFO
bpf2socks https://github.com/Asterisk4Magisk/bpf2socks commit $commit
This separate executable is GPLv3. See LICENSE. Lyris 0.3.2 changes only TC filter identifiers.
Build on Linux with Android NDK r29 and ANDROID_NDK_HOME set.
make android ABI=arm64-v8a ANDROID_API=29 ANDROID_LDFLAGS=-Wl,-z,max-page-size=16384
Output is build/android/arm64-v8a/libbpf2socks.so. Run separately as described in README.md.
INFO
tar --sort=name --mtime=@0 --owner=0 --group=0 --numeric-owner -czf "$out/bpf2socks-source.tar.gz" -C "$work" bpf2socks
make -j4 android ABI=arm64-v8a ANDROID_API=29 ANDROID_LDFLAGS=-Wl,-z,max-page-size=16384
install -m755 build/android/arm64-v8a/libbpf2socks.so "$out/"
