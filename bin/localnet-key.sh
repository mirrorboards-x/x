#!/bin/sh
# Exports the key <label> of the `test` keyring of the running `ax` validator into the file the
# localnet keys read (decision X-13): `$XDG_DATA_HOME/x/localnet-keys/<label>.key`, the private
# key as hex, permissions 0600. It only reads the container; it never stops or changes it.
#
# Usage: bin/localnet-key.sh <label>
#   AX_VALIDATOR names another container (default: ax-aura-local-1-validator-0).
set -eu

if [ "$#" -ne 1 ]; then
  echo "usage: $0 <label>" >&2
  exit 2
fi

LABEL="$1"
case "$LABEL" in
  [a-z]*) ;;
  *) echo "$0: a label starts with a lower-case letter: $LABEL" >&2; exit 2 ;;
esac
if printf '%s' "$LABEL" | grep -q '[^a-z0-9_-]'; then
  echo "$0: a label has lower-case letters, digits, - and _ only: $LABEL" >&2
  exit 2
fi

CONTAINER="${AX_VALIDATOR:-ax-aura-local-1-validator-0}"
DATA_HOME="${XDG_DATA_HOME:-$HOME/.local/share}"
DIRECTORY="$DATA_HOME/x/localnet-keys"
FILE="$DIRECTORY/$LABEL.key"

umask 077
mkdir -p "$DIRECTORY"

# `aura keys export` asks for confirmation on standard input.
HEX="$(printf 'y\n' | docker exec -i "$CONTAINER" aura keys export "$LABEL" \
  --unarmored-hex --unsafe --keyring-backend test --home /home/aura 2>/dev/null | tr -d '\r\n ')"

if ! printf '%s' "$HEX" | grep -Eq '^[0-9a-f]{64}$'; then
  echo "$0: $CONTAINER exported no private key for $LABEL" >&2
  exit 1
fi

printf '%s\n' "$HEX" > "$FILE"
chmod 600 "$FILE"
echo "$FILE"
