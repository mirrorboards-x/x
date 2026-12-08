# x

`x` is the tool of Aura for people and agents: it reads the registry of identities and
services, signs transactions and later deploys the services of the registry. It is written in
Rust once and runs in the terminal, and as one engine with a JSON protocol in a browser (WASM)
and in a Flutter app. Its
specification is [`x-spec`](https://github.com/mirrorboards-x/x-spec) (`typst compile
index.typ`); where this repository and the specification differ, the specification wins.

This is the skeleton: it proves the architecture end to end on the `ax` localnet.

| Command | What it does |
|---------|--------------|
| `x chain status` | the node of the network: chain, height, block time, version |
| `x key list` | the keys this host signs with; reaches no network |
| `x account show <ADDRESS>` | an account's number, sequence and balances |
| `x identity show <NAME>` | the identity of a name |
| `x identity list --control-key <ADDRESS>` | the identities of a control key |
| `x identity create <NAME>` | `MsgCreateIdentity` by the acting key; a plan that needs consent |
| `x service show <ADDRESS>` | the service of an address `<identity>:<name>` |
| `x service list <IDENTITY>` | the services of an identity |
| `x service create <ADDRESS>` | `MsgCreateService` with `--kind` and `--capabilities-hash`; a plan that needs consent |
| `x version`, `x completion <SHELL>`, `x network list` | the program's own commands |

Every command takes `-o text|json|name|csv` and `-h`/`--help`; one that reaches a network takes
`--network <NAME>`, one that acts with a key `--key <LABEL>`, a command `--preview` and `--yes`.
No network and no key is ever a default. Standard output carries exactly the response or the
error; the line `acting as …`, plans and questions go to standard error. Exit codes: 0 a
response, 1 an error, 2 a command written wrongly, 3 a response that waits.

Networks: the built-in `localnet` and `[[network]]` entries of
`$XDG_CONFIG_HOME/x/networks.toml`. Data: `$XDG_DATA_HOME/x/`.

## Layout

```text
Cargo.toml rust-toolchain.toml rustfmt.toml clippy.toml deny.toml
framework/
  x-core/               call context, network as data, keys and addresses, effects, errors
  x-ports/              network, clock and signer ports; the chain port over CometBFT RPC
  x-flow/               the one call flow
  x-engine/             the engine of the browser and Flutter: the flow behind JSON messages
  x-ports-substitute/   substitute ports and the world of the examples, for tests
  x-ports-conformance/  conformance suites of the simple ports and the network's test server
                        (also the program x-ports-test-server, for a browser's test)
  x-scenario/           #[scenario]: one test, natively and as WASM
  clippy.toml           the lists of decision X-8 for the framework
routers/
  x-router-<scope>/     one router in Korea's neutral form: chain, key, account, identity, service
  clippy.toml           the lists of decision X-8 for the routers
ports/
  x-ports-system/       network (reqwest, rustls) and clock of the operating system
  x-ports-browser/      network (fetch) and clock of a browser, in a window, a worker or Node
  x-ports-localnet-keys/  the localnet keys, for tests only (cargo feature localnet-keys)
hosts/
  x-host-terminal/      the program x
  x-host-browser/       the engine as a WASM module (wasm-bindgen): `new Engine(networks)`
  x-host-flutter/       the engine in an app's process, on the system's ports
contracts/              the contract snapshot of every router
check/                  x-check, the rule checker: the rules R-n, the tests T-n, x-spec's tables
bin/                    check-all.sh, test-scenarios.sh, test-browser-conformance.sh,
                        localnet-key.sh, localnet-demo.sh, localnet-browser-smoke.sh
```

A router has one fixed layout: `src/routes/<groups…>/<_kind>/<name>.rs` with `Request`,
`Response`, `Error` and `handler`, `examples/<groups…>/<_kind>/<name>/*.json`, `src/ports.rs`
with `<Scope>PortsRead` and `<Scope>Ports`, `tests/contract.rs` and `tests/scenarios.rs`.

## Build and test

`x` builds only in the layout of the mirror (`mirrorboards-aura/workspace`): it takes Korea from
`mirrorboards-lib/mirrorboards-korea` and `aura-chain-sdk` from
`mirrorboards/mirrorboards-aura/aura-chain-sdk/rs` by path. In the root of the mirror:

```sh
$MCTL sync --path mirrorboards/mirrorboards-x/x
cd mirrorboards/mirrorboards-x/x
cargo build -p x-host-terminal                          # target/debug/x, without keys
cargo build -p x-host-terminal --features localnet-keys # with the localnet keys
bin/check-all.sh                                        # every check
```

`bin/check-all.sh` runs rustfmt, the rule checker `x-check` with its tables, clippy with
`-D warnings` (natively, and for wasm32 on the browser's crates), cargo-deny, the wasm32 build of
the framework, the routers and the browser's crates, the native tests, every scenario natively
and as WASM under Node (`bin/test-scenarios.sh <crate> [<test target>…]`, through
`wasm-pack test --node`) and the conformance suites of the browser's ports in headless Chrome.
It needs cargo-deny, wasm-pack, Node, Google Chrome and x-spec beside x. A router's contract snapshot is written with
`UPDATE_KOREA_CONTRACT_SNAPSHOT=1 cargo test -p x-router-<scope>`, the terminal's text
snapshots with `UPDATE_X_TERMINAL_SNAPSHOTS=1 cargo test -p x-host-terminal`.

## The rule checker

`check/` is `x-check` (x-spec, decision X-20): the one list of rules R-n
(`check/src/rules.rs`, with its exceptions, each naming the decision that allows it) and the
one list of tests T-n (`check/src/tests.rs`, with the place of each test). It reads the Cargo
manifests (`cargo metadata --no-deps`) and the sources (syn) and never builds. It needs x-spec
beside x in the mirror (`$MCTL sync --path mirrorboards/mirrorboards-x/x-spec`).

```sh
cargo run -p x-check                        # every rule; a finding names its place and the fix
cargo run -p x-check -- --rule R-10         # one rule
cargo run -p x-check -- tables              # write ../x-spec/generated/{rules,tests}-table.typ
cargo run -p x-check -- tables --check      # fail when those tables differ from the lists
```

A rule another mechanism enforces (the wasm32 build, korea-build, Korea's contract, a router's
`tests/contract.rs`, clippy) is on the list with its mechanism, and the summary says so. A new
rule or test goes into the list, then `cargo run -p x-check -- tables`, and both repositories are
committed.

## The browser and Flutter

Both hosts are thin wrappers of one engine, `x-engine` (x-spec, decision X-23): the call flow on
the host's ports, on one thread, with the routers of the terminal and a signer that holds no key
yet. The page or the app gives the network descriptions at the start, as a JSON array of
objects with `name`, `chain_id`, `rpc`, `fee_denom`, `gas_price`, `gas_adjustment` and `kind`;
no network is built in. Every call is one message, and gets one reply:

```text
→ {"call": {"id": 7, "operation": "identity.query.show", "network": "localnet",
            "key": null, "consent": "given", "request": {"name": "acme"}}}
← {"id": 7, "result": {…}}
← {"id": 7, "error": {"error_type": "not_found", "code": "identity_not_found", …}}
→ {"cancel": {"id": 7}}
```

Every field is required, `null` included. `consent` is `given` or `none`: the engine never asks a
person, and a page shows a plan by calling it as a query. A cancel gets no reply; a message the
engine cannot read gets an error `message_invalid`, with `id` `null` when its id cannot be read.

- Browser: `const engine = new Engine(networks)`, `await engine.call(message)` (a promise of the
  reply's text) and `engine.cancel(message)`, on `fetch` and the browser's clock.
- Flutter: `FlutterEngine::start(networks)`, `engine.call(message).await`,
  `engine.cancel(message).await` and `engine.stop()`, on the system's ports, the engine on a
  thread of its own. There is no flutter_rust_bridge, Dart package or mobile build yet.

The browser's ports pass their conformance suites in headless Chrome, in a window and in a
worker; the network's suite talks to the test server of `x-ports-conformance`, started as its
own program:

```sh
bin/test-browser-conformance.sh   # wasm-pack test --headless --chrome, around the test server
```

The test T-10 (`cargo test -p x-host-flutter --test shapes`) sends the same calls through the
browser's and the app's engine and compares the replies field by field. With the localnet
running, `bin/localnet-browser-smoke.sh <IDENTITY>` builds the browser's engine as a package for
Node and reads `chain.query.status` and `identity.query.show <IDENTITY>` through it, live; it is
not part of `check-all.sh`.

## The demo

With the `ax` localnet `aura-local-1` running (RPC at `http://localhost:26657`, validator
container `ax-aura-local-1-validator-0`):

```sh
bin/localnet-demo.sh
```

It builds `x` as a release with `localnet-keys`, exports the funded key `tenant` of the
validator's `test` keyring with `bin/localnet-key.sh tenant` into
`$XDG_DATA_HOME/x/localnet-keys/tenant.key`, reads the chain, the key and its account, creates
the identity `demo-<suffix>` (plan first, then with `--yes`) and its service
`demo-<suffix>:public`, and reads both back. It stops and changes nothing else.
