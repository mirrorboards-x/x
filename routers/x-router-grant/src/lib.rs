//! The router `grant`: the grants of `x/authz` and the allowances of `x/feegrant` an identity's
//! active key gives its delegated keys (x-spec, decision X-30). Every command is one
//! transaction of the acting key, so the vault asks once.
//!
//! - `grant create --grantee <LABEL> --spend-limit <COINS> [--expires <TIME>]` grants a
//!   delegated key of the signer each type of its scope (`MsgGrant` of a
//!   `GenericAuthorization`) until `--expires` or until revoked, and an allowance for its
//!   `MsgExec` up to `--spend-limit`, without a term; the acting key must be the current active
//!   key of the delegated key's identity. An allowance the pair holds already is revoked first;
//!   one with an expiration the chain has not passed is refused, since `x/feegrant` v0.2.0 would
//!   delete the new allowance at that time;
//! - `grant renew --spend-limit <COINS> [--expires <TIME>] [--grantee <ADDRESS>]` grants every
//!   grant of the acting key the chain shows again with the new term, and each grantee's
//!   allowance with the new limit;
//! - `grant revoke --grantee <ADDRESS>` revokes every grant of the pair and its allowance;
//! - `grant list (--granter <ADDRESS> | --grantee <ADDRESS>)` lists the grants and allowances of
//!   one side, from the chain.
//!
//! Each command's plan shows what it grants or revokes, the term, "until revoked" when there is
//! none, and the fee, and needs consent.

#![forbid(unsafe_code)]

pub mod grant;
pub mod ports;

korea_core::neutral_router! {
    router: XGrantRouter,
    context: x_core::CallContext,
    ports: ports::GrantPortsRead,
    command_ports: ports::GrantPorts,
    namespace: "grant",
    description: "Grant, renew, revoke and list the grants an identity's active key gives its delegated keys.",
    groups: {},
}
