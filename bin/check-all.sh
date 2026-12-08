#!/bin/sh
# Every check of x, for a person and for CI (x-spec, chapter "Testy, CI i wydania"), in the
# order of the levels: rules (fmt, the rule checker x-check and the tables it writes into x-spec,
# clippy natively and for wasm32, cargo-deny, the wasm32 build of the framework, the routers and
# the browser's crates), native tests, the scenarios as WASM, then the browser's ports in
# headless Chrome.
#
# Usage: bin/check-all.sh
# Needs the pinned toolchain (rust-toolchain.toml), cargo-deny, wasm-pack, Node and Google
# Chrome, and x-spec beside x in the mirror (../x-spec), whose decisions and tables x-check reads.
set -eu

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

# The crates of a layer, as `-p` arguments.
packages_of() {
  for MANIFEST in "$@"; do
    printf -- '-p %s ' "$(basename "$(dirname "$MANIFEST")")"
  done
}

echo "== rustfmt"
cargo fmt --all -- --check

echo "== the rules of x-check, and its tables in x-spec"
cargo run --quiet -p x-check
cargo run --quiet -p x-check -- tables --check

echo "== clippy"
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p x-host-terminal --all-targets --features localnet-keys -- -D warnings
# The browser's crates have code and tests for wasm32 only.
cargo clippy --target wasm32-unknown-unknown -p x-ports-browser -p x-host-browser --all-targets -- -D warnings

echo "== cargo-deny"
cargo deny check

echo "== the framework, the routers and the browser's crates for wasm32-unknown-unknown"
# shellcheck disable=SC2046
cargo build --target wasm32-unknown-unknown $(packages_of framework/*/Cargo.toml routers/*/Cargo.toml) -p x-ports-browser -p x-host-browser

echo "== tests natively"
cargo test --workspace
cargo test -p x-host-terminal --features localnet-keys

echo "== scenarios natively and as WASM"
bin/test-scenarios.sh framework/x-ports chain
bin/test-scenarios.sh framework/x-ports-substitute conformance
bin/test-scenarios.sh framework/x-engine protocol
bin/test-scenarios.sh hosts/x-host-browser engine
for ROUTER in routers/*/; do
  bin/test-scenarios.sh "${ROUTER%/}"
done

echo "== the browser's ports in headless Chrome"
bin/test-browser-conformance.sh

echo "== every check passed"
