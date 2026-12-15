#!/bin/sh
# Every check of x, for a person and for CI (x-spec, chapter "Testy, CI i wydania"), in the
# order of the levels: rules (fmt, the rule checker x-check and the tables it writes into x-spec,
# clippy natively and for wasm32, cargo-deny, the wasm32 build of the framework, the routers and
# the browser's crates), native tests, the scenarios as WASM, then the browser's ports in
# headless Chrome.
#
# Usage: bin/check-all.sh
# Needs the pinned toolchain (rust-toolchain.toml), cargo-deny, wasm-pack, Node, Google Chrome and
# the Dart SDK (Flutter's), and x-spec beside x in the mirror (../x-spec), whose decisions and
# tables x-check reads.
#
# Every cargo command that resolves the graph runs with `--locked`, here and in the scripts it
# calls: a change that would rewrite Cargo.lock (a new dependency of x, or of Korea's crates on
# their main) fails the check instead of being resolved again in silence. rustfmt resolves
# nothing.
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
bin/rustfmt.sh --check

echo "== the rules of x-check, and its tables in x-spec"
cargo run --locked --quiet -p x-check
cargo run --locked --quiet -p x-check -- tables --check

echo "== clippy"
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo clippy --locked -p x-host-terminal --all-targets --features localnet-keys -- -D warnings
# The browser's crates have code and tests for wasm32 only.
cargo clippy --locked --target wasm32-unknown-unknown -p x-ports-browser -p x-host-browser --all-targets -- -D warnings

echo "== cargo-deny"
cargo deny --locked check

echo "== the framework, the routers and the browser's crates for wasm32-unknown-unknown"
# shellcheck disable=SC2046
cargo build --locked --target wasm32-unknown-unknown $(packages_of framework/*/Cargo.toml routers/*/Cargo.toml) -p x-ports-browser -p x-host-browser

echo "== tests natively"
cargo test --locked --workspace
cargo test --locked -p x-host-terminal --features localnet-keys

echo "== the Dart package of the Flutter host"
# Its tests replay the examples of the contracts, which lie three levels above the package.
(
  cd hosts/x-host-flutter/dart
  dart pub get --enforce-lockfile
  dart format --output=none --set-exit-if-changed .
  dart analyze --fatal-infos
  dart test
)

echo "== scenarios natively and as WASM"
bin/test-scenarios.sh framework/x-ports chain data_keys signers bucket_keys key_service files connection
bin/test-scenarios.sh framework/x-ports-substitute conformance data_keys_open node xs3 bme market replicas
bin/test-scenarios.sh framework/x-engine protocol
bin/test-scenarios.sh framework/x-flow streams
bin/test-scenarios.sh framework/x-hpke rfc9180_vectors differential
bin/test-scenarios.sh hosts/x-host-browser engine format_vectors reference_vectors bucket_prefixes
# The page's function of a stream's items has no native twin: WASM only.
wasm-pack test --node hosts/x-host-browser --test js_callback --locked
# The browser refuses `tls_roots` (X-10) at the page's constructor and in a call of its network
# port: WASM only, since a `JsError` and `fetch` exist there only.
wasm-pack test --node hosts/x-host-browser --test constructor --locked
wasm-pack test --node ports/x-ports-browser --test tls_roots --locked
for ROUTER in routers/*/; do
  bin/test-scenarios.sh "${ROUTER%/}"
done

echo "== the browser's ports in headless Chrome"
bin/test-browser-conformance.sh

echo "== every check passed"
