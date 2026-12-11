#!/bin/sh
# The end-to-end ceremony of the vault's first stage (xvault-spec XV-28) on a localnet, as x
# runs it. The vault's CI runs it against its own localnet and test vault; it is the one source
# of the scenario on x's side. It stops nothing and changes nothing but the chain.
#
# Given an identity name and the labels of two keys of the terminal's signer (the vault, or the
# localnet keys beside it), it:
#
# 1. checks the node answers and both labels are keys x signs with;
# 2. creates the identity in two transactions: the control key's MsgCreateIdentity offering the
#    active key, with the MsgSend that creates the active key's account, then the active key's
#    MsgAcceptKey;
# 3. funds the hosting account of the identity, which pays the deposit of its services (aura-spec
#    SV-9, ID-73), through the caller's `--fund-command`, then lets the active key, funded only
#    by that MsgSend, create the service `<name>:public` and pay its fee;
# 4. checks on the chain that the identity has both keys in their roles and no pending offer.
#
# The control key must hold enough for the name, the identity's deposit, the funds and the fees
# before it runs. The script funds nothing itself: x has no transfer command, so the hosting
# account, whose address `x identity show` gives, is funded by `--fund-command` with
# `--hosting-funds` uakt, which must cover the deposit of the service. On failure it names the
# step, x's error code and message, and ends with 1; on success with 0.
#
# Usage:
#   bin/localnet-vault-demo.sh --rpc <URL> --name <NAME> --key <CONTROL LABEL>
#     --active-key <ACTIVE LABEL> --active-key-funds <AMOUNT IN uakt>
#     --hosting-funds <AMOUNT IN uakt> --fund-command <EXECUTABLE> [--x-bin <PATH>]
#
# - `--rpc`: the node's CometBFT RPC on a loopback host. `http://localhost:26657` is x's built-in
#   network `localnet`; another address gets a network of the kind `local` of its own, written to
#   a temporary `XDG_CONFIG_HOME`. Either way the chain is `aura-local-1`.
# - `--fund-command`: an executable the script runs as `<EXECUTABLE> <ADDRESS> <AMOUNT IN uakt>`;
#   it puts that much on the address from an account of the caller's (the localnet's `tenant`)
#   and ends with 0 only when the coins are in a block.
#   On a localnet, bin/localnet-fund.sh is that program: it funds from `tenant` through the
#   validator container.
# - `--x-bin`: the x binary; without it, `target/release/x` of this repository.
# - The vault's socket is found as x finds it: through `XDG_RUNTIME_DIR`.
#
# Needs jq and shasum; it checks them before anything else.
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"

fail() {
  echo "localnet-vault-demo: $*" >&2
  exit 1
}

MISSING=""
for TOOL in jq shasum; do
  if ! command -v "$TOOL" >/dev/null 2>&1; then
    MISSING="$MISSING $TOOL"
  fi
done
if [ -n "$MISSING" ]; then
  fail "needs these tools, which are not on PATH:$MISSING"
fi

RPC=""
NAME=""
KEY=""
ACTIVE_KEY=""
FUNDS=""
HOSTING_FUNDS=""
FUND_COMMAND=""
X="$ROOT/target/release/x"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --rpc | --name | --key | --active-key | --active-key-funds | --hosting-funds | \
      --fund-command | --x-bin)
      [ "$#" -ge 2 ] || fail "$1 needs a value"
      case "$1" in
        --rpc) RPC="$2" ;;
        --name) NAME="$2" ;;
        --key) KEY="$2" ;;
        --active-key) ACTIVE_KEY="$2" ;;
        --active-key-funds) FUNDS="$2" ;;
        --hosting-funds) HOSTING_FUNDS="$2" ;;
        --fund-command) FUND_COMMAND="$2" ;;
        --x-bin) X="$2" ;;
      esac
      shift 2
      ;;
    *) fail "unknown argument $1" ;;
  esac
done
for REQUIRED in RPC NAME KEY ACTIVE_KEY FUNDS HOSTING_FUNDS FUND_COMMAND; do
  eval "VALUE=\${$REQUIRED}"
  [ -n "$VALUE" ] || fail "--$(echo "$REQUIRED" | tr 'A-Z_' 'a-z-') is required"
done
[ "$KEY" != "$ACTIVE_KEY" ] || fail "--key and --active-key name the same key; the ceremony needs two"
case "$HOSTING_FUNDS" in
  *[!0123456789]* | 0*) fail "--hosting-funds is no positive integer: $HOSTING_FUNDS" ;;
esac
[ -x "$FUND_COMMAND" ] || fail "--fund-command $FUND_COMMAND is no executable"
[ -x "$X" ] || fail "no x binary at $X; build it (cargo build --release -p x-host-terminal) or give --x-bin"

case "$RPC" in
  http://localhost:26657 | http://localhost:26657/)
    NETWORK="localnet"
    ;;
  *)
    NETWORK="vault-demo"
    CONFIG="$(mktemp -d)"
    trap 'rm -rf "$CONFIG"' EXIT
    mkdir -p "$CONFIG/x"
    cat >"$CONFIG/x/networks.toml" <<EOF
[[network]]
name = "$NETWORK"
chain_id = "aura-local-1"
rpc = "$RPC"
fee_denom = "uakt"
gas_price = "0.025"
gas_adjustment = "1.5"
kind = "local"
EOF
    export XDG_CONFIG_HOME="$CONFIG"
    ;;
esac

STEP=""
OUT=""
# Runs x for the step named first, with JSON output kept in OUT; ends the script with the step,
# x's error code and message when x fails.
step() {
  STEP="$1"
  shift
  printf '\n== %s\n$ x %s\n' "$STEP" "$*" >&2
  if OUT="$("$X" "$@" -o json)"; then
    printf '%s\n' "$OUT"
    return 0
  fi
  CODE="$(printf '%s' "$OUT" | jq -r '.error.code // "unknown"' 2>/dev/null || echo unknown)"
  MESSAGE="$(printf '%s' "$OUT" | jq -r '.error.message // empty' 2>/dev/null || printf '%s' "$OUT")"
  fail "step \"$STEP\" failed: $CODE: $MESSAGE"
}

# Ends the script at the current step when the check is false.
check() {
  if [ "$1" != "$2" ]; then
    fail "step \"$STEP\" failed: $3: expected $2, found $1"
  fi
}

step "the node answers" chain status --network "$NETWORK" >/dev/null

step "both keys are keys of the signer" key list >/dev/null
CONTROL_ADDRESS="$(printf '%s' "$OUT" | jq -r --arg label "$KEY" '.keys[] | select(.label == $label) | .address')"
ACTIVE_ADDRESS="$(printf '%s' "$OUT" | jq -r --arg label "$ACTIVE_KEY" '.keys[] | select(.label == $label) | .address')"
[ -n "$CONTROL_ADDRESS" ] || fail "step \"$STEP\" failed: key_not_found: x key list has no key $KEY"
[ -n "$ACTIVE_ADDRESS" ] || fail "step \"$STEP\" failed: key_not_found: x key list has no key $ACTIVE_KEY"

step "the control key has an account" account show "$CONTROL_ADDRESS" --network "$NETWORK"

step "the plan of the identity" identity create "$NAME" --key "$KEY" --active-key "$ACTIVE_KEY" \
  --active-key-funds "$FUNDS" --network "$NETWORK" --preview

step "the identity in two transactions" identity create "$NAME" --key "$KEY" \
  --active-key "$ACTIVE_KEY" --active-key-funds "$FUNDS" --network "$NETWORK" --yes
ACCEPTANCE="$(printf '%s' "$OUT" | jq -r '.acceptance.hash // empty')"
[ -n "$ACCEPTANCE" ] || fail "step \"$STEP\" failed: the answer has no acceptance transaction"

step "the hosting account of the identity" identity show "$NAME" --network "$NETWORK"
HOSTING_ADDRESS="$(printf '%s' "$OUT" | jq -r '.hosting_account')"
case "$HOSTING_ADDRESS" in
  aura1*) ;;
  *) fail "step \"$STEP\" failed: the answer has no hosting account: $HOSTING_ADDRESS" ;;
esac
STEP="the hosting account is funded"
printf '\n== %s\n$ %s %s %s\n' "$STEP" "$FUND_COMMAND" "$HOSTING_ADDRESS" "$HOSTING_FUNDS" >&2
"$FUND_COMMAND" "$HOSTING_ADDRESS" "$HOSTING_FUNDS" >&2 ||
  fail "step \"$STEP\" failed: $FUND_COMMAND ended with an error"
step "the hosting account holds the funds" account show "$HOSTING_ADDRESS" --network "$NETWORK"
HELD="$(printf '%s' "$OUT" | jq -r '[.balances[] | select(.denom == "uakt") | .amount | tonumber] | add // 0')"
[ "$HELD" -ge "$HOSTING_FUNDS" ] ||
  fail "step \"$STEP\" failed: the hosting account $HOSTING_ADDRESS holds $HELD uakt, want $HOSTING_FUNDS"

HASH="$(printf '%s capabilities' "$NAME" | shasum -a 256 | cut -d ' ' -f 1)"
step "a service created by the active key" service create "$NAME:public" --kind xmcp \
  --capabilities-hash "$HASH" --key "$ACTIVE_KEY" --network "$NETWORK" --yes

step "the identity has both keys in their roles" identity show "$NAME" --network "$NETWORK"
check "$(printf '%s' "$OUT" | jq -r '.identity.control_key')" "$CONTROL_ADDRESS" "the control key"
check "$(printf '%s' "$OUT" | jq -r '.identity.active_key')" "$ACTIVE_ADDRESS" "the active key"
check "$(printf '%s' "$OUT" | jq -r '.identity.pending_active_key')" "null" "the pending active key"
check "$(printf '%s' "$OUT" | jq -r '.identity.pending_control_key')" "null" "the pending control key"

printf '\nlocalnet-vault-demo: %s has the control key %s and the active key %s, which created %s:public\n' \
  "$NAME" "$CONTROL_ADDRESS" "$ACTIVE_ADDRESS" "$NAME" >&2
