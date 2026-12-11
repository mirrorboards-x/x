//! The router `service`: the services of Aura's registry (aura-spec, `services.typ`). A
//! service's address is `<identity>:<name>`.
//!
//! - `service show <ADDRESS>` gives the service of an address (`ServiceByAddress`);
//! - `service list <IDENTITY>` gives the services of an identity (`ServicesByIdentity`);
//! - `service create <ADDRESS>` sends `MsgCreateService` with `--kind` and
//!   `--capabilities-hash`, signed by the acting key, which must be the identity's active key.
//!   The acting key pays the fee; the deposit comes from the hosting account of the identity's
//!   organization (SV-9), which must spend at least the deposit. When the simulation fails for
//!   lack of funds and that account spends less, the refusal is
//!   `hosting_account_funds_insufficient`; any other refusal comes first. Its plan checks all that
//!   on the chain, names the account, shows the deposit and the fee, and needs consent.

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
