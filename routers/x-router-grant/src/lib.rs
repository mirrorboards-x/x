//! The router `grant`: the grants of `x/authz` and the allowances of `x/feegrant` an identity's
//! active key gives its delegated keys (x-spec, decision X-30). Every command is one
//! transaction of the acting key, so the vault asks once.
//!
//! - `grant create --grantee <LABEL|ADDRESS> --spend-limit <COINS> [--expires <TIME>]` grants a
//!   delegated key of the signer each type of its scope (`MsgGrant` of a
//!   `GenericAuthorization`) until `--expires` or until revoked, and an allowance for its
//!   `MsgExec` up to `--spend-limit`, without a term; the acting key must be the current active
//!   key of the delegated key's identity, never a delegated key. An allowance the pair holds
//!   already is revoked first; one with an expiration, passed or not, or of a shape x does not
//!   read is refused, since `x/feegrant` v0.2.0 keeps the expiration queued and would delete the
//!   new allowance when it takes it;
//! - `grant renew --spend-limit <COINS> [--expires <TIME>] [--grantee <ADDRESS>]` grants again,
//!   with the new term, the `GenericAuthorization` grants of types of the scope of each delegated
//!   key of the acting key's identity on the signer's list of keys, or of the one `--grantee`
//!   names, and the pair's allowance with the new limit; every other grant and allowance stays,
//!   listed;
//! - `grant revoke --grantee <ADDRESS>` revokes every grant of the pair and its allowance, each
//!   by the message type it allows, and lists the grants whose type x cannot derive;
//! - `grant list (--granter <ADDRESS> | --grantee <ADDRESS>)` lists the grants and allowances of
//!   one side, from the chain, an allowance of a shape x does not read as of an unknown kind.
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
