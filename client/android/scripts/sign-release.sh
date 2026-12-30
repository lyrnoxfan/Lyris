#!/usr/bin/env bash
# Sign only an Android release build. Keep the keystore outside the checkout.
set -euo pipefail
cd "$(dirname "$0")/.."
tools="${ANDROID_HOME:?}/build-tools/37.0.0"
keys="${LYRIS_SIGNING_DIR:?Set the absolute signing directory}"
tag="${1:?vMAJOR.MINOR.PATCH}"
[[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]
core=../../target/aarch64-linux-android/release/lyris
input=app/build/outputs/apk/release/app-release-unsigned.apk
dir="../../dist/$tag"
info=$("$tools/aapt2" dump badging "$input")
[[ $info == *"package: name='org.lyris.client'"* && $info == *"versionName='${tag#v}'"* && $info != *application-debuggable* ]]
mkdir -p "$dir"
apk="$dir/Lyris-$tag-arm64-v8a.apk"
"$tools/apksigner" sign --ks "$keys/lyris.p12" --ks-key-alias lyris --ks-pass "file:$keys/password" --out "$apk" "$input"
scripts/verify-apk.sh "$core" "$apk"
cert=$("$tools/apksigner" verify --print-certs "$apk" | awk '/certificate SHA-256 digest:/ {print $NF}')
[[ $cert == "$(cat signing-sha256.txt)" ]]
(cd "$dir" && sha256sum "$(basename "$apk")" > SHA256SUMS && sha256sum -c SHA256SUMS)
