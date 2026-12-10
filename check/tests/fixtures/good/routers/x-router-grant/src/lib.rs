//! The router `grant`.

#![forbid(unsafe_code)]

pub mod ports;

korea_core::neutral_router! {
    router: XGrantRouter,
    context: x_core::CallContext,
    ports: ports::GrantPortsRead,
    namespace: "grant",
    description: "The grants.",
    groups: {},
}
