#!/bin/sh
# The demo of the skeleton (x-spec, chapter "Szkielet"): x against the running `ax` localnet
# `aura-local-1`, built as a release with the cargo feature `localnet-keys`. It stops nothing
# and creates identities and services whose names carry a random suffix.
#
# Every run acts with fresh keys: the chain lets a key be the active key of one identity only.
# The demo writes two random secp256k1 keys into the localnet keys and funds the first, the
# control key, from the validator's `tenant` with bin/localnet-fund.sh, which uses the node's own
# CLI in the validator container: x has no general transfer command (decision A-29). With it, it
# creates two identities:
#
# - `demo-<suffix>`, whose active key is the control key itself, in one transaction;
# - `demo-<suffix>-two`, whose active key is the second key, in two: the control key's
#   transaction also sends the second key the fee of its acceptance and 2 AKT of funds, which
#   create its account, and the second key accepts its offer in its own transaction. The second
#   key, funded only so, then creates a service of that identity and pays its fee.
#
# The deposit of a service, 1 AKT, does not come from the key that signs the creation but from
# the hosting account of the identity's organization (aura-spec SV-9, ID-73). So before each
# identity creates its service, the demo funds that account with the 1 AKT deposit from `tenant`,
# with the same script: the account's address is the one `x identity show` gives.
#
# It removes the key files when it ends. The identities and services stay on the localnet.
#
# Usage: bin/localnet-demo.sh
#   AX_VALIDATOR names another validator container (default: ax-aura-local-1-validator-0).
# Needs cargo, docker, openssl, jq, awk, tr and shasum; it checks them before anything else.
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

MISSING=""
for TOOL in cargo docker openssl jq awk tr shasum; do
  if ! command -v "$TOOL" >/dev/null 2>&1; then
    MISSING="$MISSING $TOOL"
  fi
done
if [ -n "$MISSING" ]; then
  echo "the demo needs these tools, which are not on PATH:$MISSING" >&2
  exit 1
fi

CONTAINER="${AX_VALIDATOR:-ax-aura-local-1-validator-0}"
SUFFIX="$(LC_ALL=C tr -dc 'a-z0-9' </dev/urandom | head -c 6)"
NAME="demo-$SUFFIX"
KEY="demo-$SUFFIX"
TWO="demo-$SUFFIX-two"
ACTIVE_KEY="demo-$SUFFIX-active"
KEYS="${XDG_DATA_HOME:-$HOME/.local/share}/x/localnet-keys"
KEY_FILE="$KEYS/$KEY.key"
ACTIVE_KEY_FILE="$KEYS/$ACTIVE_KEY.key"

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

printf '\n# fresh keys %s and %s in %s\n' "$KEY" "$ACTIVE_KEY" "$KEYS"
umask 077
mkdir -p "$KEYS"
trap 'rm -f "$KEY_FILE" "$ACTIVE_KEY_FILE"' EXIT
openssl rand -hex 32 > "$KEY_FILE"
openssl rand -hex 32 > "$ACTIVE_KEY_FILE"

step key list
ADDRESS="$("$X" key list -o csv | awk -F, -v key="$KEY" '$1 == key { print $3 }')"
if [ -z "$ADDRESS" ]; then
  echo "the key $KEY is not in x key list" >&2
  exit 1
fi

# Sends $2 uakt from tenant to the address $1 with bin/localnet-fund.sh, x's one funder, which
# ends only when the transaction ran in a block, and waits until the account of $1 shows in x.
fund() {
  printf '\n# fund %s with %s uakt from tenant in %s\n' "$1" "$2" "$CONTAINER"
  AX_VALIDATOR="$CONTAINER" "$ROOT/bin/localnet-fund.sh" "$1" "$2"
  TRIES=0
  until "$X" account show "$1" --network localnet >/dev/null 2>&1; do
    TRIES=$((TRIES + 1))
    if [ "$TRIES" -ge 30 ]; then
      echo "the account $1 has no funds after 30 s" >&2
      exit 1
    fi
    sleep 1
  done
}

# Funds the hosting account of the identity $1 with the deposit of one service, 1 AKT (SV-9).
fund_hosting_account() {
  HOSTING_ADDRESS="$("$X" identity show "$1" --network localnet -o json | jq -r '.hosting_account')"
  fund "$HOSTING_ADDRESS" 1000000
}

fund "$ADDRESS" 20000000

step account show "$ADDRESS" --network localnet
step identity create "$NAME" --key "$KEY" --network localnet --preview
step identity create "$NAME" --key "$KEY" --network localnet --yes
step identity show "$NAME" --network localnet -o json

fund_hosting_account "$NAME"
HASH="$(printf '%s capabilities' "$NAME" | shasum -a 256 | cut -d ' ' -f 1)"
step service create "$NAME:public" --kind xmcp --capabilities-hash "$HASH" \
  --key "$KEY" --network localnet --yes
step service list "$NAME" --network localnet
step service show "$NAME:public" --network localnet

printf '\n# %s: the active key %s, which has no account yet, accepts in its own transaction\n' \
  "$TWO" "$ACTIVE_KEY"
step identity create "$TWO" --active-key "$ACTIVE_KEY" --active-key-funds 2000000 \
  --key "$KEY" --network localnet --preview
step identity create "$TWO" --active-key "$ACTIVE_KEY" --active-key-funds 2000000 \
  --key "$KEY" --network localnet --yes -o json
step identity show "$TWO" --network localnet -o json
ACTIVE_ADDRESS="$("$X" key list -o csv | awk -F, -v key="$ACTIVE_KEY" '$1 == key { print $3 }')"
ACCEPTED="$("$X" identity show "$TWO" --network localnet -o json | jq -r '.identity.active_key')"
if [ "$ACCEPTED" != "$ACTIVE_ADDRESS" ]; then
  echo "the active key of $TWO is $ACCEPTED, not $ACTIVE_ADDRESS" >&2
  exit 1
fi
step account show "$ACTIVE_ADDRESS" --network localnet

fund_hosting_account "$TWO"
HASH="$(printf '%s capabilities' "$TWO" | shasum -a 256 | cut -d ' ' -f 1)"
step service create "$TWO:public" --kind xmcp --capabilities-hash "$HASH" \
  --key "$ACTIVE_KEY" --network localnet --yes
step service show "$TWO:public" --network localnet
