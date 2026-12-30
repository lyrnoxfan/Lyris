#!/bin/sh
set -eu
here=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd -P)
"$here/install.sh" "$@"
if [ -z "${DESTDIR:-}" ] && [ -d /run/systemd/system ]; then
    systemctl try-restart lyris.service
fi
