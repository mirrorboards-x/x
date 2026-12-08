//! The router `chain`.

#![forbid(unsafe_code)]

pub mod ports;

korea_core::neutral_router! {
    router: XChainRouter,
    context: x_core::CallContext,
    ports: ports::ChainPortsRead,
    namespace: "chain",
    description: "The chain.",
    groups: {},
}
