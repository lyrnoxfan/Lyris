#!/usr/bin/env bash
# Local images only. No exposed ports or external networking.
set -euo pipefail
cd "$(dirname "$0")/.."
bin=$(realpath "${1:-target/release/lyris}")
test -x "$bin"
stage=$(mktemp -d "$PWD/target/staging.XXXXXX")
trap 'rm -rf -- "$stage"' EXIT
install -m755 "$bin" "$stage/lyris"
for img in debian:12-slim debian:13-slim ubuntu:22.04; do
  echo "Checking $img"
  docker run --rm -i --pull never --network none --read-only --user 65532:65532 \
    --pids-limit=128 --cap-drop ALL --security-opt=no-new-privileges \
    --tmpfs /work:rw,noexec,nosuid,size=16m,uid=65532,gid=65532,mode=0700 \
    --mount "type=bind,src=$stage/lyris,dst=/usr/local/bin/lyris,readonly" \
    "$img" sh -eu <<'IN_CONTAINER'
umask 077
cd /work
lyris --version
lyris init --dir authority --listen 127.0.0.1:4433 --addr 127.0.0.1:4433 --server-name localhost
lyris users invite smoke --dir authority >invite
mkdir runtime runtime/invites
cp authority/server.json authority/users.json runtime/
mv authority/invites/* runtime/invites/
cd runtime
lyris check server.json --server
lyris server server.json &
server=$!
trap 'kill -TERM "$server" 2>/dev/null || true' EXIT
sleep 1
lyris enroll - < ../invite > ../node
lyris probe ../node
kill -HUP "$server"
sleep 1
lyris probe ../node
kill -TERM "$server"
wait "$server"
trap - EXIT
IN_CONTAINER
done
