//! The router `identity`: the identities of Aura's registry (aura-spec, `identities.typ`).
//!
//! - `identity show <NAME>` gives the identity of a name (`IdentityByName`);
//! - `identity list --control-key <ADDRESS>` gives the identities of a control key
//!   (`IdentitiesByControlKey`);
//! - `identity create <NAME>` sends `MsgCreateIdentity` signed by the acting key, which becomes
//!   the control key; the active key is the same address unless `--active-key` names another
//!   (ID-46, ID-47). Its plan shows the name's price, the deposit and the fee, and needs
//!   consent.

#![forbid(unsafe_code)]

pub mod identity;
pub mod ports;
pub mod queries;

korea_core::neutral_router! {
    router: XIdentityRouter,
    context: x_core::CallContext,
    ports: ports::IdentityPortsRead,
    command_ports: ports::IdentityPorts,
    namespace: "identity",
    description: "Show, list and create the identities of Aura's registry.",
    groups: {},
}
