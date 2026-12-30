#!/usr/bin/env bash
# Local, unpublished distribution. Run after tests on a clean, committed tree.
set -euo pipefail
cd "$(dirname "$0")/.."
test -z "$(git status --porcelain)" || { echo 'Commit or set aside pending changes first.' >&2; exit 1; }
out=${1:-dist/lyris-$(git rev-parse --short HEAD)}
mkdir -p "$(dirname "$out")"
mkdir "$out"
install -m755 target/release/lyris "$out/lyris-linux-amd64"
install -m755 target/aarch64-unknown-linux-gnu/release/lyris "$out/lyris-linux-arm64"
install -m755 target/aarch64-linux-android/release/lyris "$out/lyris-android-arm64"
install -m644 client/android/app/build/outputs/apk/debug/app-debug.apk "$out/lyris-arm64-test.apk"
install -m755 client/android/scripts/recover-android.sh "$out/"
unzip -p "$out/lyris-arm64-test.apk" lib/arm64-v8a/liblyris.so | cmp - "$out/lyris-android-arm64"
git rev-parse HEAD > "$out/REVISION"
git archive --format=tar.gz --prefix=lyris/ -o "$out/source.tar.gz" HEAD
git bundle create "$out/lyris.bundle" refs/heads/main HEAD
git bundle verify "$out/lyris.bundle"
python3 scripts/sbom.py > "$out/dependencies.cdx.json"
python3 scripts/notices.py > "$out/CARGO-NOTICES.txt"
cp README.md README_EN.md LICENSE TEST_REPORT.md SECURITY.md "$out/"
(
  cd "$out"
  LC_ALL=C sha256sum -- * > ../.lyris-checksums-$$
  mv ../.lyris-checksums-$$ SHA256SUMS
  sha256sum -c SHA256SUMS
)
