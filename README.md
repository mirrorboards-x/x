# x

`x` is the tool of Aura for people and agents: it reads the registry of identities and
services, signs transactions and later deploys the services of the registry. It is written in
Rust once and runs in the terminal, and later in a browser (WASM) and in a Flutter app. Its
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
  x-ports-substitute/   substitute ports and the world of the examples, for tests
  x-ports-conformance/  conformance suites of the simple ports and the network's test server
  x-scenario/           #[scenario]: one test, natively and as WASM
  clippy.toml           the lists of decision X-8 for the framework
routers/
  x-router-<scope>/     one router in Korea's neutral form: chain, key, account, identity, service
  clippy.toml           the lists of decision X-8 for the routers
ports/
  x-ports-system/       network (reqwest, rustls) and clock of the operating system
  x-ports-localnet-keys/  the localnet keys, for tests only (cargo feature localnet-keys)
hosts/
  x-host-terminal/      the program x
contracts/              the contract snapshot of every router
bin/                    check-all.sh, test-scenarios.sh, localnet-key.sh, localnet-demo.sh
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

`bin/check-all.sh` runs rustfmt, clippy with `-D warnings`, cargo-deny, the wasm32 build of the
framework and the routers, the native tests and every scenario natively and as WASM under Node
(`bin/test-scenarios.sh <crate> [<test target>…]`, through `wasm-pack test --node`). It needs
cargo-deny, wasm-pack and Node. A router's contract snapshot is written with
`UPDATE_KOREA_CONTRACT_SNAPSHOT=1 cargo test -p x-router-<scope>`, the terminal's text
snapshots with `UPDATE_X_TERMINAL_SNAPSHOTS=1 cargo test -p x-host-terminal`.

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
