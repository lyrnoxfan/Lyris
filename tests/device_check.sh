#!/usr/bin/env bash
# Verify the read-only ADB parser with synthetic outputs only.
set -euo pipefail
cd "$(dirname "$0")/.."
dir=$(mktemp -d)
trap 'rm -rf -- "$dir"' EXIT
export ANDROID_SERIAL=fixture PATH="$dir:$PATH"
cat >"$dir/adb" <<'STUB'
#!/usr/bin/env bash
set -eu
test "$1" = -s && test "$2" = fixture
case "$3 $*" in
    get-state*) echo device;;
    *pidof*) echo "${UI:-ui-absent}";;
    *rule\ show*)
        test -n "${HOOK:-}" || exit 0
        echo "9060: from all to fd7a:7374:6572:6973::/64 lookup 28400";;
    *route\ show*)
        test -n "${HOOK:-}" || exit 0
        echo "local fd7a:7374:6572:6973::/64 dev lo table 28400 proto 242 scope host";;
    *) echo fixture;;
esac
STUB
chmod 700 "$dir/adb"
test_stage() { scripts/device-check.sh "$1" >/dev/null 2>&1; }
test_stage before
test_stage after
HOOK=both test_stage running
HOOK=both test_stage detached
if HOOK=both UI=ui-running test_stage detached || test_stage running || HOOK=both test_stage after || test_stage running; then
    echo "Device probe accepted an invalid state" >&2
    exit 1
fi
echo 'PASS device probe parser, UI absence and matching bpf2socks token routes'
