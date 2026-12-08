//! The router `key`.

#![forbid(unsafe_code)]

pub mod ports;

korea_core::neutral_router! {
    router: XKeysRouter,
    context: x_core::CallContext,
    ports: ports::KeyPortsRead,
    namespace: "keys",
    description: "The key.",
    groups: {},
}
