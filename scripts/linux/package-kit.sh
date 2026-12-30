#!/usr/bin/env bash
# Build a self-contained offline kit from a trusted Linux build. No secrets.
set -euo pipefail
[[ $# == 3 && ( $1 == amd64 || $1 == arm64 ) ]] || {
    echo 'Usage: package-kit.sh amd64|arm64 BINARY OUTPUT_DIR' >&2; exit 2
}
repo=$(cd -- "$(dirname -- "$0")/../.." && pwd -P)
arch=$1
tmp=$(mktemp -d)
trap 'rm -rf -- "$tmp"' EXIT
mkdir -p -- "$3"
out=$(realpath "$3")
name=Lyris-linux-$arch.tar.gz
kit=$tmp/lyris
install -Dm755 -- "$2" "$kit/lyris-linux-$arch"
for file in lyris.sh scripts/linux/install.sh scripts/linux/uninstall.sh; do
    install -Dm755 "$repo/$file" "$kit/$file"
done
for file in deploy/lyris.service LICENSE; do
    install -Dm644 "$repo/$file" "$kit/$file"
done
(
    cd "$kit"
    sha256sum "lyris-linux-$arch" lyris.sh scripts/linux/*.sh deploy/lyris.service LICENSE > kit.sha256
    sha256sum --quiet -c kit.sha256
)
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime=@0 -C "$tmp" -czf "$out/$name" lyris
(cd "$out" && sha256sum "$name" > "$name.sha256")
