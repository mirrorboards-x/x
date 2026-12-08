#!/bin/sh
# The demo of the skeleton (x-spec, chapter "Szkielet"): x against the running `ax` localnet
# `aura-local-1`, built as a release with the cargo feature `localnet-keys`. It stops nothing
# and creates an identity and a service whose names carry a random suffix.
#
# Every run acts with a fresh key: the chain lets a key be the active key of one identity only,
# and the new identity's active key is the acting key. The demo writes a random secp256k1 key
# into the localnet keys, funds its account from the validator's `tenant` through the node's own
# CLI in the validator container (a transfer is not x's: decision A-29), and removes the key file
# when it ends. The identity and the service stay on the localnet.
#
# Usage: bin/localnet-demo.sh
#   AX_VALIDATOR names another validator container (default: ax-aura-local-1-validator-0).
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

CONTAINER="${AX_VALIDATOR:-ax-aura-local-1-validator-0}"
SUFFIX="$(LC_ALL=C tr -dc 'a-z0-9' </dev/urandom | head -c 6)"
NAME="demo-$SUFFIX"
KEY="demo-$SUFFIX"
KEYS="${XDG_DATA_HOME:-$HOME/.local/share}/x/localnet-keys"
KEY_FILE="$KEYS/$KEY.key"

echo "== building x (release, localnet-keys)" >&2
cargo build --locked --release --quiet -p x-host-terminal --features localnet-keys
X="$ROOT/target/release/x"

# Prints the command, then runs it.
step() {
  printf '\n$ x %s\n' "$*"
  "$X" "$@"
}

step version
step network list
step chain status --network localnet

printf '\n# a fresh key %s in %s\n' "$KEY" "$KEYS"
umask 077
mkdir -p "$KEYS"
openssl rand -hex 32 > "$KEY_FILE"
trap 'rm -f "$KEY_FILE"' EXIT

step key list
ADDRESS="$("$X" key list -o csv | awk -F, -v key="$KEY" '$1 == key { print $3 }')"
if [ -z "$ADDRESS" ]; then
  echo "the key $KEY is not in x key list" >&2
  exit 1
fi

printf '\n# fund %s from tenant in %s\n' "$ADDRESS" "$CONTAINER"
docker exec "$CONTAINER" aura tx bank send tenant "$ADDRESS" 20000000uakt \
  --keyring-backend test --home /home/aura --chain-id aura-local-1 \
  --gas auto --gas-adjustment 1.5 --gas-prices 0.025uakt --yes --output json >/dev/null
TRIES=0
until "$X" account show "$ADDRESS" --network localnet >/dev/null 2>&1; do
  TRIES=$((TRIES + 1))
  if [ "$TRIES" -ge 30 ]; then
    echo "the account $ADDRESS has no funds after 30 s" >&2
    exit 1
  fi
  sleep 1
done

step account show "$ADDRESS" --network localnet
step identity create "$NAME" --key "$KEY" --network localnet --preview
step identity create "$NAME" --key "$KEY" --network localnet --yes
step identity show "$NAME" --network localnet -o json

HASH="$(printf '%s capabilities' "$NAME" | shasum -a 256 | cut -d ' ' -f 1)"
step service create "$NAME:public" --kind xmcp --capabilities-hash "$HASH" \
  --key "$KEY" --network localnet --yes
step service list "$NAME" --network localnet
step service show "$NAME:public" --network localnet
