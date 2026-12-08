//! The router `account`.

#![forbid(unsafe_code)]

pub mod ports;

korea_core::neutral_router! {
    router: XAccountRouter,
    context: x_core::CallContext,
    ports: ports::AccountPortsRead,
    namespace: "account",
    description: "The account.",
    groups: {},
}
