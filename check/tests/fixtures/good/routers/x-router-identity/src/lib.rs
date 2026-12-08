//! The router `identity`.

#![forbid(unsafe_code)]

pub mod ports;

korea_core::neutral_router! {
    router: XIdentityRouter,
    context: x_core::CallContext,
    ports: ports::IdentityPortsRead,
    namespace: "identity",
    description: "The identity.",
    groups: {},
}
