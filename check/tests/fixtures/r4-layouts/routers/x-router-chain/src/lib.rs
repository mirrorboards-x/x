//! The router `chain`, with code in its lib.rs.

#![forbid(unsafe_code)]

pub mod ports;

use std::rc::Rc;

pub fn helper() -> Rc<u8> {
    Rc::new(1)
}

korea_core::neutral_router! {
    router: XChainRouter,
    context: x_core::CallContext,
    ports: ports::ChainPortsRead,
    namespace: "chain",
    description: "The chain.",
    groups: {},
}
