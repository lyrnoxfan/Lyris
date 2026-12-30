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
    *mangle*)
        test -n "${HOOK:-}" || exit 0
        tag=012345ab
        if [[ "$*" == *ip6tables* && $HOOK == mixed ]];then tag=abababab;fi
        echo "-A OUTPUT -j LYR_O$tag"
        echo "-A PREROUTING -i lo -j LYR_P$tag"
        echo "-A LYR_P$tag -p tcp -j TPROXY"
        if [[ $HOOK != tcp ]];then echo "-A LYR_P$tag -m mark --mark 1 -p udp -j TPROXY";fi;;
    *) echo fixture;;
esac
STUB
chmod 700 "$dir/adb"
test_stage() { scripts/device-check.sh "$1" >/dev/null 2>&1; }
test_stage before
test_stage after
HOOK=both test_stage running
HOOK=both test_stage detached
if HOOK=both UI=ui-running test_stage detached || HOOK=tcp test_stage running ||
   HOOK=mixed test_stage detached || HOOK=both test_stage after || test_stage running; then
    echo "Device probe accepted an invalid state" >&2
    exit 1
fi
echo 'PASS device probe parser, UI absence, both protocols and matching hook generations'
