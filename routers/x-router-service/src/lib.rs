//! The router `service`: the services of Aura's registry (aura-spec, `services.typ`). A
//! service's address is `<identity>:<name>`.
//!
//! - `service show <ADDRESS>` gives the service of an address (`ServiceByAddress`);
//! - `service list <IDENTITY>` gives the services of an identity (`ServicesByIdentity`);
//! - `service create <ADDRESS>` sends `MsgCreateService` with `--kind` and
//!   `--capabilities-hash`, signed by the acting key, which must be the identity's active key.
//!   Its plan checks that on the chain and shows the deposit and the fee, and needs consent.

#![forbid(unsafe_code)]

pub mod ports;
pub mod queries;
pub mod service;

korea_core::neutral_router! {
    router: XServiceRouter,
    context: x_core::CallContext,
    ports: ports::ServicePortsRead,
    command_ports: ports::ServicePorts,
    namespace: "service",
    description: "Show, list and create the services of Aura's registry.",
    groups: {},
}
