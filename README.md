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
| `x key list` | the keys this host signs with, where each signs (`signs_for`) and a delegated key's scope (`delegation`: identity and types of messages); reaches no network |
| `x account show <ADDRESS>` | an account's type (`base`, `module`, `continuous_vesting`, `delayed_vesting`, `periodic_vesting`, `permanent_locked`), number, sequence and balances |
| `x identity show <NAME>` | the identity of a name and the hosting account of its organization, which pays the deposits of its services |
| `x identity list --control-key <ADDRESS>` | the identities of a control key |
| `x identity create <NAME>` | `MsgCreateIdentity` by the acting key, the control key; with `--active-key <LABEL>` of another key also a `MsgSend` of `--active-key-funds` and the fee of a second transaction, `MsgAcceptKey`, which that key signs; a plan that needs consent |
| `x identity key accept <NAME>` | `MsgAcceptKey` of every role the identity offers the acting key that the chain would accept; a plan that skips an offer the chain would refuse (a stale issuer, an active key in use) with its reason and needs consent |
| `x identity key replace <NAME>` | the key of `--role active\|control` replaced by `--new-key`: a first transaction sends it `--new-key-funds` and creates its account, a second of several signers offers and accepts the role and, for the active role with `--replaced-key <LABEL>` (the current active key), moves its grants and allowances to the identity's delegated keys on the signer's list of keys (generic grants of types of each key's scope) to the new key; without it nothing moves; the plan checks the controller can spend the funds and both fees, and needs consent |
| `x service show <ADDRESS>` | the service of an address `<identity>:<name>` |
| `x service list <IDENTITY>` | the services of an identity |
| `x service create <ADDRESS>` | `MsgCreateService` with `--kind` and `--capabilities-hash`; the acting key pays the fee, the deposit comes from the hosting account of the identity's organization, which must spend at least the deposit (`hosting_account_funds_insufficient` when a simulation fails for lack of funds and it spends less); a plan that names the account and needs consent |
| `x grant create` | the grants of the delegated key of the signer at `--grantee <ADDRESS>`: `MsgGrant` of each type of its scope until `--expires` or until revoked, and an allowance for its `MsgExec` of `--spend-limit` in the fee denomination, without a term (for a tranche-key, a delegated key whose types are exactly `MsgDrawBudget` and `MsgSettleTranche`, no `--spend-limit`: its allowance is periodic, 32000000 uakt a day, and `--spend-limit` is `spend_limit_not_for_tranche_key`; for any other key it is required, `spend_limit_required`); the acting key is its identity's active key; a plan that needs consent |
| `x grant renew` | every delegation of the acting key to a delegated key of its identity on the signer's list of keys (generic grants of types of the key's scope, and the pair's allowance), or the one of `--grantee <ADDRESS>`, granted again with a new term and `--spend-limit` (a tranche-key's allowance is built again as the periodic one and takes none); everything else stays, listed; a plan that needs consent |
| `x grant revoke` | every grant of the acting key to `--grantee <ADDRESS>` whose type of messages x derives, and its allowance, revoked; a plan that needs consent |
| `x grant list` | the grants and allowances of `--granter` or `--grantee` |
| `x version`, `x completion <SHELL>`, `x network list` | the program's own commands |

Every command takes `-o text|json` and `-h`/`--help`; one whose response has a main list also
`-o name|csv`, one that reaches a network `--network <NAME>`, one that acts with a key
`--key <LABEL>`, a command `--preview`, and a command whose plan needs consent `--yes`. Help shows
a required word as `<NAME>` and a required flag as `[required]`; at a terminal `x` asks for one
not given. No network and no key is ever a default. Standard output carries exactly the response
or the error; the line `acting as …`, plans and questions go to standard error. Ctrl-C ends a
call, a question included, with the error `cancelled`. Exit codes: 0 a response, 1 an error
(also a missing field without a terminal, `field_missing`, and a wrong `--key`,
`key_label_invalid`), 2 what the command line itself refuses (an unknown command or flag, a value
outside its list), 3 a response that waits.

With `X_DELEGATED_KEY_FILE` naming the file `xvault key export` wrote (`0600`), `x` signs with that
one delegated key alone, without the vault's daemon and the localnet keys: CI acts for its
identity's active key through its grants. With `X_DELEGATED_KEY_LABEL` naming a delegated key of the
vault, `x` signs with that key alone, without a window. Both variables together refuse every call
with `delegated_key_source_ambiguous`.

Networks: the built-in `localnet` and `[[network]]` entries of
`$XDG_CONFIG_HOME/x/networks.toml`, and `[[key_service]]` entries there that give a network, the
built-in `localnet` included, its key service (`network`, `url`, `sealing_key`, `public_key`).
A `[[network]]` may carry `tls_roots`, a multi-line string of PEM certificates that the terminal and
Flutter trust for the calls of that network, besides the webpki roots and never the system's;
`x network list` shows each root as `{fingerprint, name_constraints}`: its SHA-256 fingerprint and
its name constraints (`{permitted, excluded}`, lists of `{type, value}`; `null` for a root without
them), never the certificate; its default text has a line for each root, `no name constraints` for
a root without them. A root need not carry name constraints, and a CA for a LAN address should
permit `iPAddress /32` and exclude `dNSName ""` (RFC 5280 binds each type of name apart). One
reading of the text decides what is checked, listed and trusted: each line is trimmed of spaces and
tabs (so PEM indented in the TOML string is read), lines end with LF or CR LF, and only blank lines
lie outside the `CERTIFICATE` blocks. The browser refuses them (`tls_roots_unsupported`).
Data: `$XDG_DATA_HOME/x/`. Only a call and `x network list` read them: help, `x version` and `x completion` work without `HOME` and with a broken file.

## Layout

```text
Cargo.toml rust-toolchain.toml rustfmt.toml clippy.toml deny.toml
framework/
  x-core/               call context, network as data, keys and addresses, effects, errors
  x-ports/              network, clock, files, connection, randomness and signer ports;
                        the chain port over CometBFT RPC
  x-flow/               the one call flow
  x-fixture-router/     the framework's test router: the streams (T-26)
  x-engine/             the engine of the browser and Flutter: the flow behind JSON messages
  x-ports-substitute/   substitute ports and the world of the examples, for tests
  x-ports-conformance/  conformance suites of the simple ports, the network's test server
                        (also the program x-ports-test-server, for a browser's test) and the
                        connection's, HTTP/2 over TLS 1.3 with a certificate made for the run
  x-scenario/           #[scenario]: one test, natively and as WASM
  clippy.toml           the lists of decision X-8 for the framework
routers/
  x-router-<scope>/     one router in Korea's neutral form: chain, key, account, identity, service,
                        grant
  clippy.toml           the lists of decision X-8 for the routers
ports/
  x-ports-system/       network (reqwest, rustls), clock, files, connection (h2 over TLS 1.3,
                        certificate pinned) and randomness of the operating system
  x-ports-browser/      network (fetch), clock and randomness of a browser, in a window, a
                        worker or Node; its files and connection ports are the refusals of
                        x-ports
  x-ports-localnet-keys/  the localnet keys, for tests only (cargo feature localnet-keys)
  x-ports-xvault/       the vault xvault over its daemon's socket or the memory link, and the
                        terminal's two sources of keys: the vault and the localnet keys
  x-ports-delegated-key/  one delegated key from the vault's export file, for CI
hosts/
  x-host-terminal/      the program x
  x-host-browser/       the engine as a WASM module (wasm-bindgen): `new Engine(networks)`
  x-host-flutter/       the engine in an app's process, on the system's ports, signing through
                        the vault of the same process over the memory link
contracts/              the contract snapshot of every router
check/                  x-check, the rule checker: the rules R-n, the tests T-n, x-spec's tables
release/mirror.toml     the pinned sources of a release: x's closure in the mirror, at commits
bin/                    check-all.sh, rustfmt.sh, test-scenarios.sh,
                        test-browser-conformance.sh, localnet-key.sh, localnet-fund.sh,
                        localnet-demo.sh, localnet-vault-demo.sh, localnet-delegation-demo.sh,
                        localnet-browser-smoke.sh, pin-release.sh
```

A router has one fixed layout: `src/routes/<groups…>/<_kind>/<name>.rs` with `Request`,
`Response`, `Error` and `handler`, `examples/<groups…>/<_kind>/<name>/*.json`, `src/ports.rs`
with `<Scope>PortsRead` and `<Scope>Ports`, `tests/contract.rs` and `tests/scenarios.rs`.

## Build and test

`x` builds only in the layout of the mirror (`mirrorboards-aura/workspace`): it takes Korea from
`mirrorboards-lib/mirrorboards-korea`, `aura-chain-sdk` from
`mirrorboards/mirrorboards-aura/aura-chain-sdk/rs` and the vault's client from
`mirrorboards/mirrorboards-xvault/xvault/clients/xvault-client` by path. The tests of the vault's
signer run the test vault, whose daemon links libfido2 (`brew install libfido2`, or
`libfido2-dev`). In the root of the mirror:

```sh
$MCTL sync --path mirrorboards/mirrorboards-x/x
cd mirrorboards/mirrorboards-x/x
cargo build -p x-host-terminal                          # target/debug/x, signing with the vault
cargo build -p x-host-terminal --features localnet-keys # the vault and the localnet keys
bin/check-all.sh                                        # every check
bin/rustfmt.sh                                          # format every Rust file of x
```

`bin/check-all.sh` runs every cargo command with `--locked`: rustfmt on every Rust file of x but
x-check's fixtures (`bin/rustfmt.sh --check`; `cargo fmt` does not reach a router's routes, which
Korea's build script declares), the rule checker `x-check` with its tables, clippy with
`-D warnings` (natively, and for wasm32 on the browser's crates), cargo-deny, the wasm32 build of
the framework, the routers and the browser's crates, the native tests, every scenario natively
and as WASM under Node (`bin/test-scenarios.sh <crate> [<test target>…]`, through
`wasm-pack test --node`) and the conformance suites of the browser's ports in headless Chrome
and under Node. It needs cargo-deny, wasm-pack, Node, Google Chrome and x-spec beside x. A
router's contract snapshot is written with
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

## Release

A tag `v*` builds the binaries of `x` (`.github/workflows/release.yml`, x-spec, decisions X-24
and X-25) from pinned sources: `x` at the tag, and every other repository of its closure in the
mirror, the mirror's root included, at the commit `release/mirror.toml` of the tagged commit pins.
So the same tag always gives the same sources; CI follows the dependencies' main.

```sh
bin/pin-release.sh            # pin every entry to its checkout's commit on origin's main
cargo run -p x-check          # R-22: every repository of the closure is pinned
git commit -m "Release 0.2.0" -- Cargo.toml Cargo.lock release/mirror.toml
git tag v0.2.0 && git push origin main v0.2.0
```

`bin/pin-release.sh` finds the mirror above `x` and runs `mctl pin` on `release/mirror.toml`
(`$MCTL`, or `mctl` on the path; it needs `jq`). It refuses, and writes nothing, when a checkout
has uncommitted changes or its commit is not on its origin's main, and prints the pins. A
repository that joins x's closure is added with
`mctl add --config release/mirror.toml --rev <commit> --path <path> <git>`; the rule checker
refuses a closure the file does not pin, an entry without a full commit and an entry `x` does not
take (R-22).

## The browser and Flutter

Both hosts are thin wrappers of one engine, `x-engine` (x-spec, decision X-23): the call flow on
the host's ports, on one thread, with the routers of the terminal. The Flutter host signs through
the vault of the app's process over the memory link; the browser's signer holds no key yet. The
page or the app gives the network descriptions at the start, as a JSON array of
objects with `name`, `chain_id`, `rpc`, `fee_denom`, `gas_price`, `gas_adjustment`, `kind` and,
optionally, `keys` (`url`, `sealing_key`, `public_key`; leave the field out rather than `null`);
no network is built in. Every call is one message, and gets one reply:

```text
→ {"call": {"id": 7, "operation": "identity.query.show", "network": "localnet",
            "key": null, "consent": "given", "request": {"name": "acme"}}}
← {"id": 7, "result": {…}}
← {"id": 7, "error": {"error_type": "not_found", "code": "identity_not_found", …}}
← {"id": 7, "item": {…}}   (a stream's call: each item, before its result or error)
→ {"cancel": {"id": 7}}
```

Every field is required, `null` included. `consent` is `given` or `none`: the engine never asks a
person, and a page shows a plan by calling it as a query. A cancel gets no reply; a message the
engine cannot read gets an error `message_invalid`, with `id` `null` when its id cannot be read.

- Browser: `const engine = new Engine(networks)`, `await engine.call(message, onItem)` (a promise
  of the reply's text; `onItem` is a function that gets the text of each `item` message of a
  stream before the promise resolves, or `undefined`) and `engine.cancel(message)`, on `fetch` and
  the browser's clock.
- Flutter: `FlutterEngine::start(networks, connector)` (`connector` is a clone of the connector of
  the app's vault, `xvault_client::memory::MemoryConnector`: the engine signs through the vault
  over the memory link, in the app's process; the vault starts first and the engine stops first),
  `engine.call(message, items).await` (`items` is the
  sending end of a `futures` channel that gets the text of each `item` message of a stream),
  `engine.cancel(message).await` and `engine.stop()`, on the system's ports, the engine on a
  thread of its own. `call` and `cancel` send their message at once, so a cancel right after a
  call reaches it; `stop` takes `&self`, so any thread stops the engine while others await their
  calls: it cancels every call, gives them 5 s and ends the rest with `engine_stopped`. There is
  no flutter_rust_bridge, Dart package or mobile build yet.

An id beyond ±(2^53 − 1) is `message_invalid`. The browser's network port follows no redirect:
any status 300–399, and a browser's `opaqueredirect`, is `request_failed`.

The browser's ports pass their conformance suites in headless Chrome, in a window and in a
worker, and under Node; the network's suite talks to the test server of `x-ports-conformance`,
started as its own program:

```sh
bin/test-browser-conformance.sh   # wasm-pack test --headless --chrome and --node, around the test server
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

It builds `x` as a release with `localnet-keys` and acts with fresh keys on every run, since the
chain lets a key be the active key of one identity only: it writes random keys `demo-<suffix>`
and `demo-<suffix>-active` into `$XDG_DATA_HOME/x/localnet-keys/`, funds the first from the
validator's `tenant` with `bin/localnet-fund.sh`, reads the chain, the keys
and the account, creates the identity `demo-<suffix>` (plan first with `--preview`, then with
`--yes`) and its service `demo-<suffix>:public`, and reads both back. The deposit of a service
comes from the hosting account of its identity (the `hosting_account` of `identity show`), so the
demo funds that account with the deposit first, with the same script. Then it creates
`demo-<suffix>-two` with `--active-key demo-<suffix>-active --active-key-funds 2000000`: the first
transaction funds the second key, which has no account before, and the second key accepts its
offer in its own transaction; the demo checks that the identity shows it as the active key, and
the second key creates the service `demo-<suffix>-two:public`. It removes the key files at the
end. The identities and the services stay on the localnet; it stops nothing.

`bin/localnet-fund.sh <ADDRESS> <AMOUNT>` is the one funder of x's scripts: it sends uakt from
`tenant` through the validator container, after the node itself reports the chain `aura-local-1`,
and ends with 0 only when a block ran the transfer with code 0. It is the `--fund-command` of
`bin/localnet-vault-demo.sh` and `bin/localnet-delegation-demo.sh`, which need the vault.
`bin/localnet-key.sh <label>` exports a key of the validator's `test` keyring into the localnet
keys by hand.
