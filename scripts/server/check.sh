#!/bin/sh
# Arranca un trex-server ya empaquetado, con datos de usar y tirar, y comprueba que responde y que se para bien.
#
#   scripts/server/check.sh <programa>
set -eu

server=$1
TREX_DATA_DIR=$(mktemp -d)
export TREX_DATA_DIR
pid=
finish() {
  if [ -n "$pid" ]; then kill "$pid" 2>/dev/null || true; fi
  rm -rf "$TREX_DATA_DIR"
}
trap finish EXIT

fail() {
  echo "$1" >&2
  cat "$TREX_DATA_DIR/output.txt" >&2 || true
  exit 1
}

"$server" --version
"$server" run > "$TREX_DATA_DIR/output.txt" 2>&1 &
pid=$!
tries=0
until "$server" status --json > "$TREX_DATA_DIR/status.json" 2>/dev/null; do
  kill -0 "$pid" 2>/dev/null || fail "El servidor se cerró al arrancar."
  tries=$((tries + 1))
  [ "$tries" -lt 150 ] || fail "El servidor no respondió en 30 segundos."
  sleep 0.2
done
cat "$TREX_DATA_DIR/status.json"
"$server" stop --now
wait "$pid" || fail "El servidor no terminó bien."
pid=
echo "Arranca, responde y se para."
