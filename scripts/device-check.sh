#!/usr/bin/env bash
# Read-only device inspection. No packages, rules, routes or settings are changed.
set -euo pipefail
: "${ANDROID_SERIAL:?Set ANDROID_SERIAL explicitly for the authorized test device}"
case "${1:-}" in before|running|detached|after) stage=$1;; *) echo "usage: $0 before|running|detached|after" >&2; exit 2;; esac
device=(adb -s "$ANDROID_SERIAL")
test "$("${device[@]}" get-state)" = device
printf 'SDK %s | ABI %s | kernel %s | Private DNS %s\n' \
  "$("${device[@]}" shell getprop ro.build.version.sdk)" \
  "$("${device[@]}" shell getprop ro.product.cpu.abi)" \
  "$("${device[@]}" shell uname -r)" \
  "$("${device[@]}" shell settings get global private_dns_mode)"
if [[ $stage == detached ]]; then
  # The caller closes the UI. Never stop the user's processes from this probe.
  result=$("${device[@]}" shell 'command -v pidof >/dev/null || exit 2
    if pidof org.lyris.client >/dev/null; then echo ui-running
    else test "$?" = 1 && echo ui-absent; fi' | tr -d '\r')
  if [[ $result != ui-absent ]]; then
    echo "The Android app process is still present or could not be checked." >&2
    exit 1
  fi
  echo "No controller process found. Check forwarding independently."
fi
# Match only the bpf2socks token prefix, never print full live routes or targets.
prefix=fd7a:7374:6572:6973::/64
rules=$("${device[@]}" shell "su -c '/system/bin/ip -6 -N rule show'" | tr -d '\r')
routes=$("${device[@]}" shell "su -c '/system/bin/ip -6 -N route show table all'" | tr -d '\r')
if [[ $stage == running || $stage == detached ]]; then
  mapfile -t owned < <(grep -E "to $prefix lookup [0-9]+" <<<"$rules" || true)
  test "${#owned[@]}" -eq 1 || { echo "expected one bpf2socks token rule" >&2; exit 1; }
  table=${owned[0]##*lookup }
  table=${table%% *}
  grep -Eq "^(2|local) +$prefix +dev lo .*table $table .*proto 242" <<<"$routes"
else
  if grep -Eq "$prefix|LYR_[OP][0-9a-f]{8}" <<<"$rules$routes"; then
    echo "remaining Lyris bpf2socks route or legacy rule found" >&2
    exit 1
  fi
fi
printf 'bpf2socks %s rule checks passed\n' "$stage"
