#!/bin/sh
# Pins the sources of the next release of x (x-spec, decision X-25): every entry of
# release/mirror.toml gets the commit its checkout has in the mirror above x, through
# `mctl pin`. Then commit release/mirror.toml with the version and tag the commit `v*`;
# release.yml builds from exactly these commits.
#
# Usage: bin/pin-release.sh
# Needs mctl (or $MCTL), git and jq, and the mirror above x (the nearest directory with
# mirror.toml) with a checkout of every repository the file lists.
#
# It refuses, and writes nothing, when an entry has no rev (add a new repository with
# `mctl add --config release/mirror.toml --rev <commit>`), when a checkout is missing or has
# uncommitted changes, or when its commit is not on its origin's main. `mctl pin` then also
# refuses a checkout behind or ahead of its upstream.
set -eu

X="$(cd "$(dirname "$0")/.." && pwd)"
PINS="$X/release/mirror.toml"
MCTL="${MCTL:-mctl}"

if [ ! -f "$PINS" ]; then
  echo "pin-release: there is no $PINS" >&2
  exit 1
fi

ROOT="$(dirname "$X")"
while [ ! -f "$ROOT/mirror.toml" ]; do
  if [ "$ROOT" = / ]; then
    echo "pin-release: no mirror (a directory with mirror.toml) above $X" >&2
    exit 1
  fi
  ROOT="$(dirname "$ROOT")"
done

ENTRIES="$("$MCTL" list --config "$PINS" --format json | jq -r '.[] | "\(.path)\t\(.rev // "")"')"
if [ -z "$ENTRIES" ]; then
  echo "pin-release: $PINS lists no repository" >&2
  exit 1
fi

TAB="$(printf '\t')"
PROBLEMS=""
while IFS="$TAB" read -r ENTRY REV; do
  CHECKOUT="$ROOT/$ENTRY"
  if [ -z "$REV" ]; then
    PROBLEMS="$PROBLEMS
  $ENTRY: no rev; add it with mctl add --config release/mirror.toml --rev <commit>"
    continue
  fi
  if [ ! -d "$CHECKOUT" ] ||
    [ "$(git -C "$CHECKOUT" rev-parse --show-toplevel 2>/dev/null)" != "$(cd "$CHECKOUT" && pwd -P)" ]; then
    PROBLEMS="$PROBLEMS
  $ENTRY: no checkout at $CHECKOUT"
    continue
  fi
  if [ -n "$(git -C "$CHECKOUT" status --porcelain)" ]; then
    PROBLEMS="$PROBLEMS
  $ENTRY: uncommitted changes"
    continue
  fi
  if ! git -C "$CHECKOUT" fetch --quiet origin main; then
    PROBLEMS="$PROBLEMS
  $ENTRY: cannot fetch origin's main"
    continue
  fi
  if ! git -C "$CHECKOUT" merge-base --is-ancestor HEAD origin/main; then
    PROBLEMS="$PROBLEMS
  $ENTRY: $(git -C "$CHECKOUT" rev-parse --short HEAD) is not on origin's main"
  fi
done <<EOF
$ENTRIES
EOF

if [ -n "$PROBLEMS" ]; then
  echo "pin-release: nothing pinned; these checkouts cannot give a commit:$PROBLEMS" >&2
  exit 1
fi

"$MCTL" pin --config "$PINS" --from "$ROOT"

echo "The pins of release/mirror.toml:"
"$MCTL" list --config "$PINS" --format json | jq -r '.[] | "  \(.rev)  \(.path)"'
