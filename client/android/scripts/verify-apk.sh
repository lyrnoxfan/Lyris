#!/usr/bin/env bash
# Check signing, archive layout and every packaged native library.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${ANDROID_HOME:?Set ANDROID_HOME to the Android SDK}"
tools="$ANDROID_HOME/build-tools/37.0.0"
binary="${1:-../../target/aarch64-linux-android/release/lyris}"
apk="${2:-app/build/outputs/apk/debug/app-debug.apk}"
"$tools/apksigner" verify --verbose "$apk"
"$tools/zipalign" -c -P 16 4 "$apk"
"$tools/aapt2" dump badging "$apk" | grep -E "^(package|minSdkVersion|sdkVersion|targetSdkVersion|native-code|launchable-activity):"
"$tools/aapt2" dump xmltree "$apk" --file AndroidManifest.xml | grep -E 'android:extractNativeLibs\(.*\)=true'
manifest=$("$tools/aapt2" dump xmltree "$apk" --file AndroidManifest.xml)
[[ $manifest == *android.permission.BIND_VPN_SERVICE* && $manifest == *android.net.VpnService* ]]
[[ $manifest != *android.permission.QUERY_ALL_PACKAGES* && $manifest != *'E: queries'* ]]
unzip -p "$apk" lib/arm64-v8a/liblyris.so | cmp "$binary" -
unzip -p "$apk" lib/arm64-v8a/libbpf2socks.so | cmp build/bridge/libbpf2socks.so -
# AGP removes the .gz suffix and stores the decompressed asset in the APK.
gzip -dc build/bridge/bpf2socks-source.tar.gz | cmp <(unzip -p "$apk" assets/bpf2socks-source.tar) -
python3 - "$apk" <<'PY'
import struct
from pathlib import Path
import sys
from zipfile import ZipFile

def verify(name, raw):
    def require(value, message):
        if not value:
            raise SystemExit(f"{name} failed {message}")
    require(name.startswith("lib/arm64-v8a/"), "ABI")
    require(raw[:6] == b"\x7fELF\x02\x01" and struct.unpack_from("<HH", raw, 16) == (3, 183), "AArch64 ELF")
    start = struct.unpack_from("<Q", raw, 32)[0]
    stride, count = struct.unpack_from("<HH", raw, 54)
    require(stride >= 56 and start + stride * count <= len(raw), "program header bounds")
    loads = 0
    interpreter = None
    for i in range(count):
        kind, flags, off, virt, _, size, _, align = struct.unpack_from("<IIQQQQQQ", raw, start + i * stride)
        if kind == 1:
            require(align >= 16384 and (off - virt) % 16384 == 0, "16 KiB page alignment")
            require(flags & 3 != 3, "non-WX LOAD segments")
            loads += 1
        elif kind == 3:
            interpreter = raw[off:off + size]
        elif kind == 0x6474E551:
            require(flags & 1 == 0, "non-executable stack")
    require(loads > 0, "LOAD segments")
    if name == "lib/arm64-v8a/liblyris.so":
        require(interpreter == b"/system/bin/linker64\0", "PIE interpreter")
    print(f"Verified {name}, AArch64, 16 KiB alignment and non-WX LOAD segments")

with ZipFile(sys.argv[1]) as apk:
    root = Path("../../rules/mainland")
    # Android omits Git checkout metadata. Require an exact, duplicate-free
    # set of assets including both data files, sources and all legal notices.
    expected = {"assets/rules/mainland/" + p.name: p for p in root.iterdir()
                if p.is_file() and p.name != ".gitattributes"}
    packaged = [n for n in apk.namelist() if n.startswith("assets/rules/mainland/")]
    required = {"domains.idx","networks.idx","pins.json","update.py","README.md"}
    if not required <= {p.name for p in expected.values()} or sorted(packaged) != sorted(expected):
        raise SystemExit("Missing, extra or duplicate mainland assets")
    for name,item in expected.items():
        if apk.read(name) != item.read_bytes():
            raise SystemExit(f"Mismatched mainland file {item.name}")
    print("Verified offline mainland indexes, source converter and license notices")
    libs = [n for n in apk.namelist() if n.startswith("lib/") and n.endswith(".so")]
    if len(libs) != len(set(libs)) or "lib/arm64-v8a/liblyris.so" not in libs:
        raise SystemExit("Missing core or duplicate native libraries")
    for lib in libs:
        verify(lib, apk.read(lib))
PY
sha256sum "$binary" "$apk"
