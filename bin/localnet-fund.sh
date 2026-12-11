#!/bin/sh
# Funds an address on the running `ax` localnet from the validator's `tenant`, through the node's
# own CLI in the validator container: x has no general transfer command (decision A-29), so this
# is the one funding mechanism of x's scripts. It is the `--fund-command` of
# bin/localnet-vault-demo.sh and bin/localnet-delegation-demo.sh and the funder of
# bin/localnet-demo.sh. It stops nothing and changes nothing but the chain.
#
# Before it sends, it asks the node for its chain id and refuses any but `aura-local-1`, so it
# never funds on another chain. It sends, waits until the transaction is in a block, and ends
# with 0 only when the block ran it with code 0; otherwise it ends with 1 and says why. Bad
# arguments end with 2.
#
# Usage: bin/localnet-fund.sh <ADDRESS> <AMOUNT IN uakt>
#   <ADDRESS> is an `aura1…` address; <AMOUNT IN uakt> a positive integer.
#   AX_VALIDATOR names another validator container (default: ax-aura-local-1-validator-0).
# Needs docker and jq; it checks them before anything else.
set -eu
# The patterns below name their characters one by one, so no locale decides what a letter is.
LC_ALL=C
export LC_ALL

CHAIN_ID="aura-local-1"
CONTAINER="${AX_VALIDATOR:-ax-aura-local-1-validator-0}"

fail() {
  echo "localnet-fund: $*" >&2
  exit 1
}

if [ "$#" -ne 2 ]; then
  echo "usage: $0 <ADDRESS> <AMOUNT IN uakt>" >&2
  exit 2
fi
ADDRESS="$1"
AMOUNT="$2"
case "$ADDRESS" in
  aura1*[!abcdefghijklmnopqrstuvwxyz0123456789]* | aura1) BAD_ADDRESS=yes ;;
  aura1*) BAD_ADDRESS=no ;;
  *) BAD_ADDRESS=yes ;;
esac
if [ "$BAD_ADDRESS" = yes ]; then
  echo "localnet-fund: not an aura1… address: $ADDRESS" >&2
  exit 2
fi
case "$AMOUNT" in
  '' | *[!0123456789]* | 0*) BAD_AMOUNT=yes ;;
  *) BAD_AMOUNT=no ;;
esac
if [ "$BAD_AMOUNT" = yes ]; then
  echo "localnet-fund: the amount is no positive integer: $AMOUNT" >&2
  exit 2
fi

MISSING=""
for TOOL in docker jq; do
  if ! command -v "$TOOL" >/dev/null 2>&1; then
    MISSING="$MISSING $TOOL"
  fi
done
if [ -n "$MISSING" ]; then
  fail "needs these tools, which are not on PATH:$MISSING"
fi

NODE_CHAIN_ID="$(docker exec "$CONTAINER" aura status 2>/dev/null | jq -r '.node_info.network // empty')" ||
  NODE_CHAIN_ID=""
[ -n "$NODE_CHAIN_ID" ] || fail "the node in $CONTAINER does not report its chain id"
[ "$NODE_CHAIN_ID" = "$CHAIN_ID" ] ||
  fail "the node in $CONTAINER is on chain $NODE_CHAIN_ID, not $CHAIN_ID; nothing sent"

SENT="$(docker exec "$CONTAINER" aura tx bank send tenant "$ADDRESS" "${AMOUNT}uakt" \
  --keyring-backend test --home /home/aura --chain-id "$CHAIN_ID" \
  --gas auto --gas-adjustment 1.5 --gas-prices 0.025uakt --yes --output json)" ||
  fail "the node refused to send $AMOUNT uakt to $ADDRESS"
CHECKED="$(printf '%s' "$SENT" | jq -r '.code // 0')"
HASH="$(printf '%s' "$SENT" | jq -r '.txhash // empty')"
[ -n "$HASH" ] || fail "the node's answer has no transaction hash: $SENT"
[ "$CHECKED" = "0" ] ||
  fail "the node's check refused $HASH with code $CHECKED: $(printf '%s' "$SENT" | jq -r '.raw_log // empty')"

TRIES=0
while :; do
  if RESULT="$(docker exec "$CONTAINER" aura query tx "$HASH" --output json 2>/dev/null)"; then
    CODE="$(printf '%s' "$RESULT" | jq -r '.code // 0')"
    [ "$CODE" = "0" ] ||
      fail "the block ran $HASH with code $CODE: $(printf '%s' "$RESULT" | jq -r '.raw_log // empty')"
    echo "localnet-fund: $AMOUNT uakt to $ADDRESS in block $(printf '%s' "$RESULT" | jq -r '.height'), transaction $HASH" >&2
    exit 0
  fi
  TRIES=$((TRIES + 1))
  [ "$TRIES" -lt 30 ] || fail "transaction $HASH is in no block after 30 s"
  sleep 1
done
