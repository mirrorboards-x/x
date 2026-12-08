//! The router `identity`: the identities of Aura's registry (aura-spec, `identities.typ`).
//!
//! - `identity show <NAME>` gives the identity of a name (`IdentityByName`);
//! - `identity list --control-key <ADDRESS>` gives the identities of a control key
//!   (`IdentitiesByControlKey`);
//! - `identity create <NAME>` sends `MsgCreateIdentity` signed by the acting key, which becomes
//!   the control key; the active key is the same key, accepted at once (ID-46, ID-47), unless
//!   `--active-key` names another key of the signer by its label. That one gets the fee of its
//!   acceptance and `--active-key-funds` in the same transaction and accepts its offer in a
//!   second, signed by itself. Its plan shows the name's price, the deposit and both fees, and
//!   needs consent;
//! - `identity key accept <NAME>` accepts every key role the identity offers the acting key and
//!   the chain would accept, active and control, in one transaction; its plan shows the roles,
//!   the offers it skips because their issuer no longer controls the identity or because the
//!   acting key is the active key of another identity, and the fee, and needs consent.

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
    groups: {
        "key": "The keys of an identity: accept the roles it offers the acting key.",
    },
}
