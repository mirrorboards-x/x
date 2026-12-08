#!/bin/sh
# The scenarios of one crate on both targets (decision X-19, tests T-1 and T-2): each test target
# natively, under `cargo test`, and as WASM under Node, under `wasm-pack test --node`. Both runs
# of a target must pass and must have run the same number of tests: a test that runs on one
# target only, e.g. one marked `#[test]` instead of `#[scenario]`, fails this script.
#
# Usage: bin/test-scenarios.sh <crate directory> [<test target>...]
#   e.g. bin/test-scenarios.sh routers/x-router-identity
#        bin/test-scenarios.sh framework/x-ports chain
# Without test targets it runs `tests/scenarios.rs`, the scenarios of a router.
#
# Needs wasm-pack and Node. Scenarios touch no browser API, so Node runs the same WASM a browser
# would. wasm-pack fetches the wasm-bindgen test runner of the version in Cargo.lock itself.
# Both runs take `--locked`: Cargo.lock is never resolved again here.
set -eu

if [ "$#" -lt 1 ]; then
  echo "usage: $0 <crate directory> [<test target>...]" >&2
  exit 2
fi

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# A crate directory relative to the repository's root.
CRATE="$(cd "$ROOT/$1" && pwd)"
shift
if [ "$#" -eq 0 ]; then
  set -- scenarios
fi

NATIVE_OUTPUT="$(mktemp)"
WASM_OUTPUT="$(mktemp)"
trap 'rm -f "$NATIVE_OUTPUT" "$WASM_OUTPUT"' EXIT

# "6 passed; 0 failed; 0 ignored" from the summary line of either test runner.
counts_of() {
  sed -n 's/^test result: [a-zA-Z]*\. \([0-9]* passed; [0-9]* failed; [0-9]* ignored\).*/\1/p' "$1"
}

for TARGET in "$@"; do
  echo "== $TARGET natively"
  cargo test --locked --manifest-path "$CRATE/Cargo.toml" --test "$TARGET" 2>&1 | tee "$NATIVE_OUTPUT"
  # `tee` hides the exit code of the runner; a failed run has no "ok" summary.
  if ! grep -q '^test result: ok\.' "$NATIVE_OUTPUT"; then
    echo "$TARGET failed natively" >&2
    exit 1
  fi

  echo "== $TARGET as WASM under Node"
  wasm-pack test --node "$CRATE" --test "$TARGET" --locked 2>&1 | tee "$WASM_OUTPUT"
  if ! grep -q '^test result: ok\.' "$WASM_OUTPUT"; then
    echo "$TARGET failed as WASM" >&2
    exit 1
  fi

  NATIVE_COUNTS="$(counts_of "$NATIVE_OUTPUT")"
  WASM_COUNTS="$(counts_of "$WASM_OUTPUT")"

  if [ -z "$NATIVE_COUNTS" ] || [ "$NATIVE_COUNTS" != "$WASM_COUNTS" ]; then
    echo "$TARGET differs between the targets: natively $NATIVE_COUNTS, as WASM $WASM_COUNTS" >&2
    exit 1
  fi

  echo "== $TARGET, the same scenarios on both targets: $NATIVE_COUNTS"
done
