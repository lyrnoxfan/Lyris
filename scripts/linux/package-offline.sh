#!/usr/bin/env bash
# Emit one standalone installer from the exact checked release archives.
set -euo pipefail
cd "${1:?directory with both Linux kits}"
out=$(mktemp .offline.XXXXXXXX)
trap 'rm -f -- "$out"' EXIT
cat > "$out" <<'HEADER'
#!/usr/bin/env bash
# Lyris offline installer. Run bash lyris-offline.sh [install HOST PORT].
set +x
set -euo pipefail
umask 077
export PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
case "$(uname -m)" in
    x86_64) arch=amd64;;
    aarch64|arm64) arch=arm64;;
    *) echo 'Lyris requires AMD64 or ARM64 Linux' >&2; exit 1;;
esac
work=$(mktemp -d /tmp/lyris-offline.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
cd "$work"
HEADER
for arch in amd64 arm64; do
    kit="Lyris-linux-$arch.tar.gz"
    read -r sum file < "$kit.sha256"
    [[ $file == "$kit" && $sum =~ ^[a-f0-9]{64}$ ]]
    printf '%s  %s\n' "$sum" "$file" | sha256sum --quiet -c -
    {
        printf 'if [[ $arch == %s ]]; then\n' "$arch"
        echo "base64 -d > kit.tar.gz <<'__LYRIS_KIT__'"
        base64 "$kit"
        echo '__LYRIS_KIT__'
        printf "echo '%s  kit.tar.gz' | sha256sum --quiet -c -\n" "$sum"
        echo 'fi'
    } >> "$out"
done
cat >> "$out" <<'FOOTER'
tar -xzf kit.tar.gz --no-same-owner
(cd lyris && sha256sum --quiet -c kit.sha256)
bash lyris/lyris.sh "$@"
FOOTER
bash -n "$out"
chmod 0755 "$out"
mv -fT "$out" lyris-offline.sh
