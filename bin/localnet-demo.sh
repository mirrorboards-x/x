#!/bin/sh
# The demo of the skeleton (x-spec, chapter "Szkielet"): x against the running `ax` localnet
# `aura-local-1`, built as a release with the cargo feature `localnet-keys`. It stops nothing
# and creates an identity and a service whose names carry a random suffix.
#
# The new identity's active key is the acting key, and the chain lets a key be the active key of
# one identity only: a key runs the demo once. The plan refuses a key that acts for an identity
# already (`active_key_in_use`), and the demo stops there, before anything is signed.
#
# Usage: bin/localnet-demo.sh
#   KEY names the funded key of the validator's `test` keyring to act with (default: tenant); it
#   must be the active key of no identity.
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

KEY="${KEY:-tenant}"
SUFFIX="$(LC_ALL=C tr -dc 'a-z0-9' </dev/urandom | head -c 6)"
NAME="demo-$SUFFIX"

echo "== building x (release, localnet-keys)" >&2
cargo build --release --quiet -p x-host-terminal --features localnet-keys
X="$ROOT/target/release/x"

# Prints the command, then runs it.
step() {
  printf '\n$ x %s\n' "$*"
  "$X" "$@"
}

step version
step network list
step chain status --network localnet

printf '\n$ bin/localnet-key.sh %s\n' "$KEY"
bin/localnet-key.sh "$KEY"

step key list
ADDRESS="$("$X" key list -o csv | awk -F, -v key="$KEY" '$1 == key { print $3 }')"
if [ -z "$ADDRESS" ]; then
  echo "the key $KEY is not in x key list" >&2
  exit 1
fi

step account show "$ADDRESS" --network localnet
if ! "$X" identity create "$NAME" --key "$KEY" --network localnet --preview -o json >/dev/null 2>&1; then
  step identity create "$NAME" --key "$KEY" --network localnet --preview || true
  echo "the key $KEY cannot create the identity; with active_key_in_use, run the demo with" \
    "KEY set to a funded key that acts for no identity" >&2
  exit 1
fi
step identity create "$NAME" --key "$KEY" --network localnet --preview
step identity create "$NAME" --key "$KEY" --network localnet --yes
step identity show "$NAME" --network localnet -o json

HASH="$(printf '%s capabilities' "$NAME" | shasum -a 256 | cut -d ' ' -f 1)"
step service create "$NAME:public" --kind xmcp --capabilities-hash "$HASH" \
  --key "$KEY" --network localnet --yes
step service list "$NAME" --network localnet
step service show "$NAME:public" --network localnet
