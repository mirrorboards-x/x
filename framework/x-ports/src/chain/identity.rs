//! The identity module of Aura where more than one layer of `x` reads it: the framework reads the
//! active key a delegated key acts for (decision X-29), the routers `identity` and `grant` read
//! whose active key a key is, and the substitute node answers the same queries and error. Each is declared here once, in the lowest layer
//! that needs it.

use aura_chain_sdk::aura::identity::v1::{
    Identity, QueryIdentityByActiveKeyRequest, QueryIdentityByActiveKeyResponse,
    QueryIdentityByNameRequest, QueryIdentityByNameResponse, QueryIdentityRequest,
    QueryIdentityResponse,
};

use x_core::Address;

use super::{QueryMethod, RegisteredError};

/// The codespace of the identity module.
pub const CODESPACE: &str = "identity";

/// The identity of a name.
pub const IDENTITY_BY_NAME: QueryMethod<QueryIdentityByNameRequest, QueryIdentityByNameResponse> =
    QueryMethod::new("/aura.identity.v1.Query/IdentityByName");

/// The identity of an identifier, also a tombstone.
pub const IDENTITY_BY_ID: QueryMethod<QueryIdentityRequest, QueryIdentityResponse> =
    QueryMethod::new("/aura.identity.v1.Query/Identity");

/// The identity whose active key an address is.
pub const IDENTITY_BY_ACTIVE_KEY: QueryMethod<
    QueryIdentityByActiveKeyRequest,
    QueryIdentityByActiveKeyResponse,
> = QueryMethod::new("/aura.identity.v1.Query/IdentityByActiveKey");

/// The module's error of a missing identity (`identity/types/errors.go`).
pub const IDENTITY_NOT_FOUND: RegisteredError = RegisteredError {
    codespace: CODESPACE,
    code: 2,
    description: "identity not found",
};

/// The hosting account of the top-level identity `identity_id` (aura-spec ID-73): the plain
/// account, no module account, that `MsgHostingExec` executes its messages with and no key holds.
pub fn hosting_account(identity_id: u64) -> Address {
    Address::from_bytes(&aura_chain_sdk::identity::hosting_account_address(
        identity_id,
    ))
}

/// The hosting account of the organization of `identity` (aura-spec SV-38, SV-9): its own for a
/// top-level identity, its owner's for an identity in a namespace, which has none. The chain
/// takes the deposits of the services of the organization from it and returns them to it.
pub fn organization_hosting_account(identity: &Identity) -> Address {
    hosting_account(match identity.owner_id {
        0 => identity.id,
        owner_id => owner_id,
    })
}
