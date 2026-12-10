//! The identity module of Aura where more than one layer of `x` reads it: the framework reads the
//! active key a delegated key acts for (decision X-29), the routers `identity` and `grant` read
//! whose active key a key is, and the substitute node answers the same queries and error. Each is declared here once, in the lowest layer
//! that needs it.

use aura_chain_sdk::aura::identity::v1::{
    QueryIdentityByActiveKeyRequest, QueryIdentityByActiveKeyResponse, QueryIdentityByNameRequest,
    QueryIdentityByNameResponse,
};

use super::{QueryMethod, RegisteredError};

/// The codespace of the identity module.
pub const CODESPACE: &str = "identity";

/// The identity of a name.
pub const IDENTITY_BY_NAME: QueryMethod<QueryIdentityByNameRequest, QueryIdentityByNameResponse> =
    QueryMethod::new("/aura.identity.v1.Query/IdentityByName");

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
