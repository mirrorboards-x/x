#!/bin/sh
# The browser's engine on the running localnet `aura-local-1`, live: it builds x-host-browser as
# a WASM package for Node and runs `chain.query.status` and `identity.query.show <IDENTITY>`
# through it, on the browser's ports (`fetch` of Node) against the node's RPC at
# http://localhost:26657. It only reads. Not part of check-all: it needs the localnet.
#
# Usage: bin/localnet-browser-smoke.sh <IDENTITY>
#   e.g. bin/localnet-browser-smoke.sh demo-hgcxsi
# Needs wasm-pack and Node 18 or later.
set -eu

if [ "$#" -ne 1 ]; then
  echo "usage: $0 <IDENTITY>" >&2
  exit 2
fi
IDENTITY="$1"

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PACKAGE="$ROOT/target/x-host-browser-node"

echo "== x-host-browser as a WASM package for Node"
wasm-pack build --dev --target nodejs --out-dir "$PACKAGE" "$ROOT/hosts/x-host-browser" --locked

echo "== the engine on the localnet"
X_PACKAGE="$PACKAGE" X_IDENTITY="$IDENTITY" node <<'SCRIPT'
const { Engine } = require(process.env.X_PACKAGE);

const localnet = {
  name: "localnet",
  chain_id: "aura-local-1",
  rpc: "http://localhost:26657",
  fee_denom: "uakt",
  gas_price: "0.025",
  gas_adjustment: "1.5",
  kind: "local",
};
const engine = new Engine(JSON.stringify([localnet]));

async function call(id, operation, request) {
  const message = {
    call: { id, operation, network: "localnet", key: null, consent: "none", request },
  };
  const reply = JSON.parse(await engine.call(JSON.stringify(message)));
  console.log(JSON.stringify(reply, null, 2));
  if (reply.id !== id || !("result" in reply)) {
    throw new Error(`${operation} gave no result`);
  }
  return reply.result;
}

(async () => {
  const status = await call(1, "chain.query.status", {});
  if (status.chain_id !== localnet.chain_id) {
    throw new Error(`the node is on ${status.chain_id}, not ${localnet.chain_id}`);
  }
  const identity = await call(2, "identity.query.show", { name: process.env.X_IDENTITY });
  console.log(`the identity ${process.env.X_IDENTITY} through the browser's engine:`);
  console.log(JSON.stringify(identity));
})().catch((error) => {
  console.error(`the smoke failed: ${error.message}`);
  process.exit(1);
});
SCRIPT
