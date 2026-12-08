//! The router `key`.

#![forbid(unsafe_code)]

pub mod ports;

korea_core::neutral_router! {
    router: XKeyRouter,
    context: x_core::CallContext,
    ports: ports::KeyPortsRead,
    namespace: "key",
    description: "The key.",
    groups: {},
}
