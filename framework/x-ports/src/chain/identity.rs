//! The identity module of Aura where more than one layer of `x` reads it: the framework reads the
//! active key a delegated key acts for (decision X-29), and the routers and the substitute node
//! read and answer the same query and error. Each is declared here once, in the lowest layer
//! that needs it.

use aura_chain_sdk::aura::identity::v1::{QueryIdentityByNameRequest, QueryIdentityByNameResponse};

use super::{QueryMethod, RegisteredError};

/// The codespace of the identity module.
pub const CODESPACE: &str = "identity";

/// The identity of a name.
pub const IDENTITY_BY_NAME: QueryMethod<QueryIdentityByNameRequest, QueryIdentityByNameResponse> =
    QueryMethod::new("/aura.identity.v1.Query/IdentityByName");

/// The module's error of a missing identity (`identity/types/errors.go`).
pub const IDENTITY_NOT_FOUND: RegisteredError = RegisteredError {
    codespace: CODESPACE,
    code: 2,
    description: "identity not found",
};
