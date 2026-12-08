//! The router `chain`: the node of the call's network.
//!
//! - `chain status` gives the node's `chain_id`, height, block time and version (`status`).

#![forbid(unsafe_code)]

pub mod ports;

korea_core::neutral_router! {
    router: XChainRouter,
    context: x_core::CallContext,
    ports: ports::ChainPortsRead,
    namespace: "chain",
    description: "Show the node of the network: the chain it serves, its height and version.",
    groups: {},
}
