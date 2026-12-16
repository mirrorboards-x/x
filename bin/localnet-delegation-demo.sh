#!/bin/sh
# The end-to-end ceremony of the vault's stage 3a, delegated keys and grants (xvault-spec XV-58
# to XV-62), on a localnet, as x runs it. The vault's CI runs it after its own steps; it is the one
# source of the scenario on x's side. It stops nothing and changes nothing but the chain.
#
# Before it runs, the vault holds the identity's control and active keys (the identity made by
# bin/localnet-vault-demo.sh), a delegated key of the identity with service message types
# (`xvault key add <NAME> --delegated <LABEL> --messages …`), the next active key
# (`xvault key add <NAME> --role active`), and the delegated key exported to a file
# (`xvault key export <LABEL> --to … --out <FILE>`). Given their labels, it:
#
# 1. checks the node answers, every label is a key x signs with, and the delegated key's scope
#    names the identity;
# 2. funds the hosting account of the identity, which pays the deposits of its services (aura-spec
#    SV-9, ID-73), through the caller's `--fund-command`, and grants the delegated key its types
#    and a fee allowance from the active key (x grant create);
# 3. lets the delegated key create the service `<name>:delegated-1` for the active key, which the
#    vault signs without asking;
# 4. renews the grants (x grant renew), one transaction;
# 5. lets the same key, read from the exported file without the vault's daemon, create
#    `<name>:delegated-2`;
# 6. replaces the active key by the next one, with the grants moved, in one transaction of three
#    keys (x identity key replace);
# 7. lets the delegated key create `<name>:delegated-3`, now for the new active key;
# 8. revokes the grants (x grant revoke);
# 9. checks that the delegated key, through the vault and through the file, is refused with
#    `approval_out_of_scope` before anything is sent;
# 10. checks on the chain that the identity's active key is the next one.
#
# The script funds nothing itself: x has no transfer command, so the hosting account, whose
# address `x identity show` gives, is funded by `--fund-command` with `--hosting-funds` uakt, which
# must cover the three deposits the script needs, those of `<name>:delegated-1`,
# `<name>:delegated-2` and `<name>:delegated-3`: the creation of `<name>:delegated-4` is refused
# with `approval_out_of_scope` before anything is simulated, so it takes none. The deposit of a
# service never comes from the key that signs its creation.
# The control key pays the funds of the next active key, the fee of sending them and the fee of
# the replacement, whose first signer it is, not the hosting account's funds, which the fund
# command gives. The active key pays its own fees and, through the allowance, the fees of the
# delegated key's transactions. After the replacement the next active key pays them instead: its
# funds must cover the fee of the transaction creating `<name>:delegated-3` and the fee of the
# revocation. On failure it names the step, x's error code and message, and ends with 1; on
# success with 0.
#
# Usage:
#   bin/localnet-delegation-demo.sh --rpc <URL> --name <NAME> --key <CONTROL LABEL>
#     --active-key <ACTIVE LABEL> --delegated-key <DELEGATED LABEL>
#     --delegated-key-file <PATH> --new-active-key <NEXT ACTIVE LABEL>
#     --new-active-key-funds <AMOUNT IN uakt> --spend-limit <COINS>
#     --hosting-funds <AMOUNT IN uakt> --fund-command <EXECUTABLE>
#     [--expires <RFC 3339 TIME IN UTC>] [--x-bin <PATH>]
#
# - `--rpc`: the node's CometBFT RPC on a loopback host. `http://localhost:26657` is x's built-in
#   network `localnet`; another address gets a network of the kind `local` of its own, written to
#   a temporary `XDG_CONFIG_HOME`. Either way the chain is `aura-local-1`.
# - `--spend-limit`: the fee allowance, as the chain writes coins, e.g. `5000000uakt`.
# - `--expires`: the term of the authz grants, e.g. `2027-01-31T00:00:00Z`; without it they last
#   until revoked. The fee allowance never has a term (x-spec X-30).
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
# A delegated key's file or label in the environment would make every call of x sign with it
# alone; the script names them only where a step means it.
unset X_DELEGATED_KEY_FILE X_DELEGATED_KEY_LABEL

ROOT="$(cd "$(dirname "$0")/.." && pwd)"

fail() {
  echo "localnet-delegation-demo: $*" >&2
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
DELEGATED_KEY=""
DELEGATED_KEY_FILE=""
NEW_ACTIVE_KEY=""
NEW_ACTIVE_KEY_FUNDS=""
SPEND_LIMIT=""
HOSTING_FUNDS=""
FUND_COMMAND=""
EXPIRES=""
X="$ROOT/target/release/x"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --rpc | --name | --key | --active-key | --delegated-key | --delegated-key-file | \
      --new-active-key | --new-active-key-funds | --spend-limit | --hosting-funds | \
      --fund-command | --expires | --x-bin)
      [ "$#" -ge 2 ] || fail "$1 needs a value"
      case "$1" in
        --rpc) RPC="$2" ;;
        --name) NAME="$2" ;;
        --key) KEY="$2" ;;
        --active-key) ACTIVE_KEY="$2" ;;
        --delegated-key) DELEGATED_KEY="$2" ;;
        --delegated-key-file) DELEGATED_KEY_FILE="$2" ;;
        --new-active-key) NEW_ACTIVE_KEY="$2" ;;
        --new-active-key-funds) NEW_ACTIVE_KEY_FUNDS="$2" ;;
        --spend-limit) SPEND_LIMIT="$2" ;;
        --hosting-funds) HOSTING_FUNDS="$2" ;;
        --fund-command) FUND_COMMAND="$2" ;;
        --expires) EXPIRES="$2" ;;
        --x-bin) X="$2" ;;
      esac
      shift 2
      ;;
    *) fail "unknown argument $1" ;;
  esac
done
for REQUIRED in RPC NAME KEY ACTIVE_KEY DELEGATED_KEY DELEGATED_KEY_FILE NEW_ACTIVE_KEY \
  NEW_ACTIVE_KEY_FUNDS SPEND_LIMIT HOSTING_FUNDS FUND_COMMAND; do
  eval "VALUE=\${$REQUIRED}"
  [ -n "$VALUE" ] || fail "--$(echo "$REQUIRED" | tr 'A-Z_' 'a-z-') is required"
done
[ -r "$DELEGATED_KEY_FILE" ] || fail "cannot read the delegated key file $DELEGATED_KEY_FILE"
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
    NETWORK="delegation-demo"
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
# The delegated key file x signs with, set only around the steps that use it.
FILE=""

# Runs x with JSON output: with X_DELEGATED_KEY_FILE when FILE is set, so x signs with the file's
# key alone, and without it otherwise, so x finds the vault.
run_x() {
  if [ -n "$FILE" ]; then
    X_DELEGATED_KEY_FILE="$FILE" "$X" "$@" -o json
  else
    "$X" "$@" -o json
  fi
}

# Runs x for the step named first, with JSON output kept in OUT; ends the script with the step,
# x's error code and message when x fails.
step() {
  STEP="$1"
  shift
  printf '\n== %s\n$ x %s\n' "$STEP" "$*" >&2
  if OUT="$(run_x "$@")"; then
    printf '%s\n' "$OUT"
    return 0
  fi
  CODE="$(printf '%s' "$OUT" | jq -r '.error.code // "unknown"' 2>/dev/null || echo unknown)"
  MESSAGE="$(printf '%s' "$OUT" | jq -r '.error.message // empty' 2>/dev/null || printf '%s' "$OUT")"
  fail "step \"$STEP\" failed: $CODE: $MESSAGE"
}

# Runs x for the step named first and its expected error code second; ends the script when x
# succeeds or fails with another code.
refused() {
  STEP="$1"
  EXPECTED="$2"
  shift 2
  printf '\n== %s\n$ x %s\n' "$STEP" "$*" >&2
  if OUT="$(run_x "$@")"; then
    fail "step \"$STEP\" failed: refused: expected $EXPECTED, but x succeeded: $OUT"
  fi
  CODE="$(printf '%s' "$OUT" | jq -r '.error.code // "unknown"' 2>/dev/null || echo unknown)"
  MESSAGE="$(printf '%s' "$OUT" | jq -r '.error.message // empty' 2>/dev/null || printf '%s' "$OUT")"
  printf '%s\n' "$OUT"
  if [ "$CODE" != "$EXPECTED" ]; then
    fail "step \"$STEP\" failed: $CODE: $MESSAGE (expected $EXPECTED)"
  fi
}

# Ends the script at the current step when the check is false.
check() {
  if [ "$1" != "$2" ]; then
    fail "step \"$STEP\" failed: $3: expected $2, found $1"
  fi
}

# The address of the key labelled $1 in the last `x key list`.
address_of() {
  printf '%s' "$OUT" | jq -r --arg label "$1" '.keys[] | select(.label == $label) | .address'
}

# The capabilities hash of the service `$NAME:$1`.
capabilities_hash() {
  HASH="$(printf '%s %s capabilities' "$NAME" "$1" | shasum -a 256 | cut -d ' ' -f 1)"
  printf '%s' "$HASH"
}

step "the node answers" chain status --network "$NETWORK" >/dev/null

step "every key is a key of the signer" key list >/dev/null
CONTROL_ADDRESS="$(address_of "$KEY")"
ACTIVE_ADDRESS="$(address_of "$ACTIVE_KEY")"
DELEGATED_ADDRESS="$(address_of "$DELEGATED_KEY")"
NEW_ACTIVE_ADDRESS="$(address_of "$NEW_ACTIVE_KEY")"
for PAIR in "$KEY:$CONTROL_ADDRESS" "$ACTIVE_KEY:$ACTIVE_ADDRESS" \
  "$DELEGATED_KEY:$DELEGATED_ADDRESS" "$NEW_ACTIVE_KEY:$NEW_ACTIVE_ADDRESS"; do
  [ -n "${PAIR#*:}" ] || fail "step \"$STEP\" failed: key_not_found: x key list has no key ${PAIR%%:*}"
done
check "$(printf '%s' "$OUT" | jq -r --arg label "$DELEGATED_KEY" \
  '.keys[] | select(.label == $label) | .delegation.identity // "null"')" "$NAME" \
  "the delegated key's identity"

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

if [ -n "$EXPIRES" ]; then
  set -- --expires "$EXPIRES"
else
  set --
fi
step "the grants of the delegated key" grant create --key "$ACTIVE_KEY" \
  --grantee "$DELEGATED_ADDRESS" --spend-limit "$SPEND_LIMIT" "$@" --network "$NETWORK" --yes

step "a service by the delegated key, signed by the vault without asking" service create \
  "$NAME:delegated-1" --kind xmcp --capabilities-hash "$(capabilities_hash delegated-1)" \
  --key "$DELEGATED_KEY" --network "$NETWORK" --yes

step "the grants renewed in one transaction" grant renew --key "$ACTIVE_KEY" \
  --spend-limit "$SPEND_LIMIT" "$@" --network "$NETWORK" --yes

FILE="$DELEGATED_KEY_FILE"
step "a service by the delegated key from its file, without the vault" service create \
  "$NAME:delegated-2" --kind xmcp --capabilities-hash "$(capabilities_hash delegated-2)" \
  --key "$DELEGATED_KEY" --network "$NETWORK" --yes
FILE=""

step "the active key replaced, with its grants, in one transaction of three keys" identity key \
  replace "$NAME" --role active --key "$KEY" --new-key "$NEW_ACTIVE_KEY" \
  --new-key-funds "$NEW_ACTIVE_KEY_FUNDS" --replaced-key "$ACTIVE_KEY" --network "$NETWORK" --yes

step "a service by the delegated key for the new active key" service create \
  "$NAME:delegated-3" --kind xmcp --capabilities-hash "$(capabilities_hash delegated-3)" \
  --key "$DELEGATED_KEY" --network "$NETWORK" --yes

step "the grants revoked" grant revoke --key "$NEW_ACTIVE_KEY" --grantee "$DELEGATED_ADDRESS" \
  --network "$NETWORK" --yes

refused "the delegated key refused through the vault" approval_out_of_scope service create \
  "$NAME:delegated-4" --kind xmcp --capabilities-hash "$(capabilities_hash delegated-4)" \
  --key "$DELEGATED_KEY" --network "$NETWORK" --yes

FILE="$DELEGATED_KEY_FILE"
refused "the delegated key refused from its file" approval_out_of_scope service create \
  "$NAME:delegated-4" --kind xmcp --capabilities-hash "$(capabilities_hash delegated-4)" \
  --key "$DELEGATED_KEY" --network "$NETWORK" --yes
FILE=""

step "the identity's active key is the next one" identity show "$NAME" --network "$NETWORK"
check "$(printf '%s' "$OUT" | jq -r '.identity.control_key')" "$CONTROL_ADDRESS" "the control key"
check "$(printf '%s' "$OUT" | jq -r '.identity.active_key')" "$NEW_ACTIVE_ADDRESS" "the active key"
check "$(printf '%s' "$OUT" | jq -r '.identity.pending_active_key')" "null" "the pending active key"

printf '\nlocalnet-delegation-demo: %s acts through %s (%s) for its active key, now %s; the grants are revoked\n' \
  "$NAME" "$DELEGATED_KEY" "$DELEGATED_ADDRESS" "$NEW_ACTIVE_ADDRESS" >&2
