//! The service module of Aura where more than one layer of `x` reads it: the router `service`
//! reads a service by its address, and the budget subject of a grant (aura-spec BU-3, BU-30) is
//! resolved through the same query and named again from its identifier
//! ([`subject`](super::subject)). Each is declared here once, in the lowest layer that needs it,
//! and the substitute node answers the same queries and errors.

use aura_chain_sdk::aura::service::v1::{
    QueryServiceByAddressRequest, QueryServiceByAddressResponse, QueryServiceRequest,
    QueryServiceResponse,
};

use super::{QueryMethod, RegisteredError};

/// The codespace of the service module.
pub const CODESPACE: &str = "service";

/// The service of an address `<identity>:<name>`.
pub const SERVICE_BY_ADDRESS: QueryMethod<
    QueryServiceByAddressRequest,
    QueryServiceByAddressResponse,
> = QueryMethod::new("/aura.service.v1.Query/ServiceByAddress");

/// The service of an identifier.
pub const SERVICE_BY_ID: QueryMethod<QueryServiceRequest, QueryServiceResponse> =
    QueryMethod::new("/aura.service.v1.Query/Service");

/// The module's error of an invalid service name or address (`service/types/errors.go`).
pub const INVALID_NAME: RegisteredError = RegisteredError {
    codespace: CODESPACE,
    code: 3,
    description: "invalid service name or address",
};

/// The module's error of a missing service (`service/types/errors.go`).
pub const SERVICE_NOT_FOUND: RegisteredError = RegisteredError {
    codespace: CODESPACE,
    code: 2,
    description: "service not found",
};
