#!/system/bin/sh
# Run only on a device whose installed org.lyris.client APK you trust.
# No user-controlled filenames, config loading or system-wide firewall changes.
set -eu
test "$(id -u)" = 0 || { echo "Run from a trusted root shell." >&2; exit 1; }
pkg=org.lyris.client
user=$(am get-current-user)
case "$user" in ''|*[!0-9]*) exit 2 ;; esac
uid=$(pm list packages --user "$user" -U "$pkg" | awk -v expected="package:$pkg" '$1 == expected && $2 ~ /^uid:[0-9]+$/ { sub("uid:", "", $2); print $2 }')
case "$uid" in ''|*[!0-9]*) echo "Cannot identify app UID" >&2; exit 2 ;; esac
test "$uid" -ge 10000 || exit 2
apk=$(pm path --user "$user" "$pkg" | awk -F: '$2 ~ /^\/data\/app\/[^:]+\/base\.apk$/ {print $2;exit}')
case "$apk" in /data/app/*/base.apk) ;; *) echo "Cannot locate installed Lyris APK" >&2; exit 2 ;; esac
binary="${apk%/base.apk}/lib/arm64/liblyris.so"
test -x "$binary" && test ! -L "$binary" || { echo "Expected extracted ARM64 core" >&2; exit 2; }
exec "$binary" recover "$uid"
