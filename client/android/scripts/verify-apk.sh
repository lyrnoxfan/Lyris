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
unzip -p "$apk" lib/arm64-v8a/liblyris.so | cmp "$binary" -
python3 - "$apk" <<'PY'
import struct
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
    libs = [n for n in apk.namelist() if n.startswith("lib/") and n.endswith(".so")]
    if len(libs) != len(set(libs)) or "lib/arm64-v8a/liblyris.so" not in libs:
        raise SystemExit("Missing core or duplicate native libraries")
    for lib in libs:
        verify(lib, apk.read(lib))
PY
sha256sum "$binary" "$apk"
