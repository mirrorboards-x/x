//! The queries of the identity and service modules this router asks, each declared once with
//! its types (decision X-9), and the modules' refusals it turns into its own codes.

use aura_chain_sdk::aura::identity::v1::{QueryIdentityByNameRequest, QueryIdentityByNameResponse};
use aura_chain_sdk::aura::service::v1::{
    QueryParamsRequest, QueryParamsResponse, QueryServiceByAddressRequest,
    QueryServiceByAddressResponse, QueryServicesByIdentityRequest, QueryServicesByIdentityResponse,
};
use x_ports::chain::{ChainRefusal, QueryMethod, RegisteredError};

pub const IDENTITY_BY_NAME: QueryMethod<QueryIdentityByNameRequest, QueryIdentityByNameResponse> =
    QueryMethod::new("/aura.identity.v1.Query/IdentityByName");

pub const SERVICE_BY_ADDRESS: QueryMethod<
    QueryServiceByAddressRequest,
    QueryServiceByAddressResponse,
> = QueryMethod::new("/aura.service.v1.Query/ServiceByAddress");

pub const SERVICES_BY_IDENTITY: QueryMethod<
    QueryServicesByIdentityRequest,
    QueryServicesByIdentityResponse,
> = QueryMethod::new("/aura.service.v1.Query/ServicesByIdentity");

pub const PARAMS: QueryMethod<QueryParamsRequest, QueryParamsResponse> =
    QueryMethod::new("/aura.service.v1.Query/Params");

/// The codespace of the service module.
pub const CODESPACE: &str = "service";

/// The codespace of the identity module, whose errors of the signer's identity the service
/// module gives as they are.
pub const IDENTITY_CODESPACE: &str = "identity";

const fn error(code: u32, description: &'static str) -> RegisteredError {
    RegisteredError {
        codespace: CODESPACE,
        code,
        description,
    }
}

/// The errors of the service module, as its `types/errors.go` registers them.
pub const SERVICE_NOT_FOUND: RegisteredError = error(2, "service not found");
pub const INVALID_NAME: RegisteredError = error(3, "invalid service name or address");
pub const SERVICE_NAME_TAKEN: RegisteredError = error(4, "service name taken");
pub const INVALID_SERVICE_KIND: RegisteredError = error(5, "invalid service kind");
pub const INVALID_CAPABILITIES_HASH: RegisteredError = error(6, "invalid capabilities hash");
pub const NOT_ALLOWED: RegisteredError = error(7, "not allowed");
pub const SERVICE_NOT_EMPTY: RegisteredError = error(8, "service is not empty");
pub const SERVICE_SEALED: RegisteredError = error(9, "service is sealed");
pub const SERVICE_NOT_SEALED: RegisteredError = error(10, "service is not sealed");
pub const INVALID_LEASE: RegisteredError = error(11, "invalid lease");
pub const LEASE_NOT_FOUND: RegisteredError = error(12, "lease not found");
pub const LEASE_CLOSED: RegisteredError = error(13, "lease does not last");
pub const BINDING_EXISTS: RegisteredError = error(14, "binding exists");
pub const BINDING_NOT_FOUND: RegisteredError = error(15, "binding not found");
pub const BINDING_CONFIRMED: RegisteredError = error(16, "binding already confirmed");
pub const TOO_MANY_BINDINGS: RegisteredError = error(17, "too many bindings");
pub const INVALID_SEALED_CONTENT: RegisteredError = error(18, "invalid sealed content");
pub const SEALED_CONTENT_TOO_LARGE: RegisteredError = error(19, "sealed content too large");
pub const INVALID_PARAMS: RegisteredError = error(20, "invalid params");

/// The errors of the signer's identity, which the service module takes from the identity
/// module with their codespace and codes.
pub const IDENTITY_NOT_FOUND: RegisteredError = RegisteredError {
    codespace: IDENTITY_CODESPACE,
    code: 2,
    description: "identity not found",
};
pub const IDENTITY_DISABLED: RegisteredError = RegisteredError {
    codespace: IDENTITY_CODESPACE,
    code: 9,
    description: "identity disabled",
};

/// The one table of the errors the service module refuses with: its own and the two of the
/// signer's identity. A refusal is mapped through it ([`ChainRefusal::registered_in`]).
pub const ERRORS: &[RegisteredError] = &[
    SERVICE_NOT_FOUND,
    INVALID_NAME,
    SERVICE_NAME_TAKEN,
    INVALID_SERVICE_KIND,
    INVALID_CAPABILITIES_HASH,
    NOT_ALLOWED,
    SERVICE_NOT_EMPTY,
    SERVICE_SEALED,
    SERVICE_NOT_SEALED,
    INVALID_LEASE,
    LEASE_NOT_FOUND,
    LEASE_CLOSED,
    BINDING_EXISTS,
    BINDING_NOT_FOUND,
    BINDING_CONFIRMED,
    TOO_MANY_BINDINGS,
    INVALID_SEALED_CONTENT,
    SEALED_CONTENT_TOO_LARGE,
    INVALID_PARAMS,
    IDENTITY_NOT_FOUND,
    IDENTITY_DISABLED,
];

/// Whether the chain answered that the object asked for does not exist: the SDK's "key not
/// found" of a query, or the service's or the identity's own error.
pub fn is_not_found(refusal: &ChainRefusal) -> bool {
    let error = refusal.registered_in(ERRORS);

    refusal.is_not_found()
        || error == Some(&SERVICE_NOT_FOUND)
        || error == Some(&IDENTITY_NOT_FOUND)
}
