#!/bin/sh
# rustfmt on every Rust file of x, with the arguments given (`--check` in bin/check-all.sh, none
# to format). `cargo fmt` reaches only the modules it finds from each crate's root, and a
# router's routes are modules that Korea's build script declares, so it never sees them. The list
# is x's own files, tracked or new and not ignored: the repositories x takes by path (Korea,
# aura-chain-sdk, xvault) check their own formatting. x-check's fixtures are its broken inputs,
# kept as they are. The edition is 2024, every crate's, as the workspace's rustfmt.toml leaves it
# to the caller.
#
# Usage: bin/rustfmt.sh [--check]
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

# An empty list would let rustfmt read stdin and pass: x must be its own git repository here.
git ls-files --error-unmatch Cargo.toml >/dev/null
git ls-files -z --cached --others --exclude-standard '*.rs' ':!:check/tests/fixtures' |
  xargs -0 rustfmt --edition 2024 "$@"
