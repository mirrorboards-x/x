#!/bin/sh
# The conformance suites of the browser's ports in headless Chrome, in a window and in a worker,
# and under Node (decision X-18, test T-4). The network's suite talks to the test server of
# x-ports-conformance: this script starts it as the program x-ports-test-server, gives its
# address to the wasm build in X_PORTS_TEST_SERVER, runs the tests and stops the server.
#
# Usage: bin/test-browser-conformance.sh
# Needs wasm-pack and Google Chrome; wasm-pack fetches the chromedriver of the installed Chrome.
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

SERVER_OUTPUT="$(mktemp)"
SERVER_PID=""
stop_server() {
  if [ -n "$SERVER_PID" ]; then
    kill "$SERVER_PID" 2>/dev/null || true
  fi
  rm -f "$SERVER_OUTPUT"
}
trap stop_server EXIT INT TERM

echo "== the network's test server"
cargo build --locked -p x-ports-conformance --bin x-ports-test-server
# Cargo puts the binary under CARGO_TARGET_DIR when it is set, as in a job on a check host.
"${CARGO_TARGET_DIR:-$ROOT/target}/debug/x-ports-test-server" >"$SERVER_OUTPUT" &
SERVER_PID=$!

# The server writes its address as its first line once it listens.
ATTEMPT=0
while [ ! -s "$SERVER_OUTPUT" ]; do
  ATTEMPT=$((ATTEMPT + 1))
  if [ "$ATTEMPT" -gt 100 ]; then
    echo "the test server did not start" >&2
    exit 1
  fi
  sleep 0.1
done
X_PORTS_TEST_SERVER="$(head -n 1 "$SERVER_OUTPUT")"
export X_PORTS_TEST_SERVER
echo "== the test server listens at $X_PORTS_TEST_SERVER"

for TARGET in conformance_in_window conformance_in_worker; do
  echo "== $TARGET in headless Chrome"
  wasm-pack test --headless --chrome ports/x-ports-browser --test "$TARGET" --locked
done

echo "== conformance_in_node under Node"
wasm-pack test --node ports/x-ports-browser --test conformance_in_node --locked

echo "== the browser's ports conform"
