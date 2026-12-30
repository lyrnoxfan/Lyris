#!/usr/bin/env bash
# Local, unpublished distribution. Run after tests on a clean, committed tree.
set -euo pipefail
cd "$(dirname "$0")/.."
test -z "$(git status --porcelain)" || { echo 'Commit or set aside pending changes first.' >&2; exit 1; }
test "$(git symbolic-ref --short HEAD)" = main || { echo 'Package the tested main revision.' >&2; exit 1; }
out=${1:-dist/lyris-$(git rev-parse --short HEAD)}
mkdir -p "$(dirname "$out")"
mkdir "$out"
install -m755 target/release/lyris "$out/lyris-linux-amd64"
install -m755 target/aarch64-unknown-linux-gnu/release/lyris "$out/lyris-linux-arm64"
install -m755 target/aarch64-linux-android/release/lyris "$out/lyris-android-arm64"
install -m644 client/android/app/build/outputs/apk/debug/app-debug.apk "$out/lyris-arm64-test.apk"
install -m755 client/android/scripts/recover-android.sh "$out/"
unzip -p "$out/lyris-arm64-test.apk" lib/arm64-v8a/liblyris.so | cmp - "$out/lyris-android-arm64"
if [[ -n "${LYRIS_RELEASE_TAG:-}" ]]; then
    tag=$LYRIS_RELEASE_TAG
    [[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]
    apk="Lyris-$tag-arm64-v8a.apk"
    (cd "dist/$tag" && sha256sum -c SHA256SUMS)
    client/android/scripts/verify-apk.sh ../../target/aarch64-linux-android/release/lyris "../../dist/$tag/$apk"
    cert=$("$ANDROID_HOME/build-tools/37.0.0/apksigner" verify --print-certs "dist/$tag/$apk" | awk '/certificate SHA-256 digest:/ {print $NF}')
    [[ $cert == "$(cat client/android/signing-sha256.txt)" ]]
    install -m644 "dist/$tag/$apk" "$out/$apk"
fi
git rev-parse HEAD > "$out/REVISION"
git archive --format=tar.gz --prefix=lyris/ -o "$out/source.tar.gz" HEAD
git bundle create "$out/lyris.bundle" refs/heads/main HEAD
git bundle verify "$out/lyris.bundle"
python3 scripts/sbom.py > "$out/dependencies.cdx.json"
python3 scripts/notices.py > "$out/CARGO-NOTICES.txt"
# Keep documentation links, command paths and the offline deployment kit usable
# directly in the distribution. Include only versioned files.
git archive HEAD | tar -xf - -C "$out"
if [[ -n "${2:-}" ]]; then
    # Only pass an explicitly reviewed, credential-free test evidence archive.
    install -m644 "$2" "$out/evidence.tar.gz"
fi
(
  cd "$out"
  find . -type f ! -path ./SHA256SUMS -print0 |
    LC_ALL=C sort -z | xargs -0 sha256sum -- > SHA256SUMS
  sha256sum --quiet -c SHA256SUMS
)
