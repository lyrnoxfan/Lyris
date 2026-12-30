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
# Match only Lyris hook names, never print a device's full firewall or live targets.
generation=
for family in iptables ip6tables; do
  rules=$("${device[@]}" shell "su -c '/system/bin/$family -w 2 -t mangle -S'" | tr -d '\r')
  if [[ $stage == running || $stage == detached ]]; then
    mapfile -t hooks < <(grep -E '^-A OUTPUT -j LYR_O[0-9a-f]{8}$' <<<"$rules")
    test "${#hooks[@]}" -eq 1 || { echo "$family expected one owned OUTPUT hook" >&2; exit 1; }
    tag=${hooks[0]##*LYR_O}
    [[ -z $generation || $generation == "$tag" ]] || { echo "Mixed session generations" >&2; exit 1; }
    generation=$tag
    grep -Fxq -- "-A PREROUTING -i lo -j LYR_P$tag" <<<"$rules"
    for protocol in tcp udp; do
      grep -Eq "^-A LYR_P$tag (.* )?-p $protocol .*TPROXY" <<<"$rules"
    done
  elif grep -Eq 'LYR_[OP][0-9a-f]{8}' <<<"$rules"; then
    echo "$family has remaining Lyris rules" >&2
    exit 1
  fi
  printf '%s %s hook checks passed\n' "$family" "$stage"
done
