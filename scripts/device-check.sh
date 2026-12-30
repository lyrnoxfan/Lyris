#!/usr/bin/env bash
# Read-only device inspection. No packages, rules, routes or settings are changed.
set -euo pipefail
: "${ANDROID_SERIAL:?Set ANDROID_SERIAL explicitly for the authorized test device}"
case "${1:-}" in before|running|after) stage=$1;; *) echo "usage: $0 before|running|after" >&2; exit 2;; esac
device=(adb -s "$ANDROID_SERIAL")
test "$("${device[@]}" get-state)" = device
printf 'SDK %s | ABI %s | kernel %s | Private DNS %s\n' \
  "$("${device[@]}" shell getprop ro.build.version.sdk)" \
  "$("${device[@]}" shell getprop ro.product.cpu.abi)" \
  "$("${device[@]}" shell uname -r)" \
  "$("${device[@]}" shell settings get global private_dns_mode)"
# Match only Lyris hook names, never print a device's full firewall or live targets.
for family in iptables ip6tables; do
  rules=$("${device[@]}" shell "su -c '/system/bin/$family -w 2 -t mangle -S'" | tr -d '\r')
  seen=$(printf '%s\n' "$rules" | grep -Ec 'LYR_[OP][0-9a-f]{8}' || true)
  if [[ $stage == running ]]; then
    printf '%s\n' "$rules" | grep -Eq '^-A OUTPUT -j LYR_O[0-9a-f]{8}$'
    printf '%s\n' "$rules" | grep -Eq '^-A PREROUTING -i lo -j LYR_P[0-9a-f]{8}$'
    for protocol in tcp udp; do
      printf '%s\n' "$rules" | grep -Eq "^-A LYR_P[0-9a-f]{8} .* -p $protocol .*TPROXY|^-A LYR_P[0-9a-f]{8} -p $protocol .*TPROXY"
    done
  else
    test "$seen" = 0 || { echo "$family has remaining Lyris rules" >&2; exit 1; }
  fi
  printf '%s %s hook checks passed\n' "$family" "$stage"
done
