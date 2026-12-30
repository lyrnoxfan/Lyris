#!/usr/bin/env bash
# Stage release files in a clean directory alongside the already signed APK.
set -euo pipefail
cd "$(dirname "$0")/.."
tag=${1:?version tag}
[[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]
grep -Fxq "    tag=$tag" lyris.sh
out=dist/$tag
apk=Lyris-$tag-arm64-v8a.apk
[[ -s $out/$apk ]]
if [[ -n ${2:-} ]]; then
    (cd "$2" && sha256sum --quiet -c SHA256SUMS)
    for arch in amd64 arm64; do
        scripts/linux/package-kit.sh "$arch" "$2/lyris-linux-$arch" "$out"
    done
    cp "$2/CARGO-NOTICES.txt" "$2/dependencies.cdx.json" "$out/"
fi
install -m 0755 lyris.sh "$out/"
scripts/linux/package-offline.sh "$out"
(
    cd "$out"
    unzip -p "$apk" lib/arm64-v8a/liblyris.so > lyris-android-arm64
    chmod 755 lyris-android-arm64
    sha256sum "$apk" lyris-android-arm64 lyris.sh lyris-offline.sh Lyris-linux-*.tar.gz{,.sha256} \
        CARGO-NOTICES.txt dependencies.cdx.json > SHA256SUMS
    sha256sum -c SHA256SUMS
)
