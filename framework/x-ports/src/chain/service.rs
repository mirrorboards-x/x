//! The service module of Aura where more than one layer of `x` reads it: the router `service`
//! reads a service by its address, and the budget subject of a grant (aura-spec BU-3, BU-30) is
//! resolved through the same query and named again from its identifier
//! ([`subject`](super::subject)). Each is declared here once, in the lowest layer that needs it,
//! and the substitute node answers the same queries and errors. The router `s3` reads the services
//! of an identity and the live bindings of one (SV-14, SV-40) to name the provider near it
//! (XS-16).

use aura_chain_sdk::aura::service::v1::{
    Binding, QueryBindingsRequest, QueryBindingsResponse, QueryServiceByAddressRequest,
    QueryServiceByAddressResponse, QueryServiceRequest, QueryServiceResponse,
    QueryServicesByIdentityRequest, QueryServicesByIdentityResponse, Service,
};

use super::{ChainError, ChainRead, QueryMethod, RegisteredError};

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

/// The services of an identity, in pages.
pub const SERVICES_BY_IDENTITY: QueryMethod<
    QueryServicesByIdentityRequest,
    QueryServicesByIdentityResponse,
> = QueryMethod::new("/aura.service.v1.Query/ServicesByIdentity");

/// The bindings of a service, live or not, in pages.
pub const BINDINGS: QueryMethod<QueryBindingsRequest, QueryBindingsResponse> =
    QueryMethod::new("/aura.service.v1.Query/Bindings");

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

/// The services of the identity `identity_id`, every page of them.
pub async fn services_of_identity(
    chain: &ChainRead,
    identity_id: u64,
) -> Result<Vec<Service>, ChainError> {
    chain
        .query_every_page(
            SERVICES_BY_IDENTITY,
            |pagination| QueryServicesByIdentityRequest {
                identity_id,
                pagination: Some(pagination),
            },
            |response| (response.services, response.pagination),
        )
        .await
}

/// The bindings of the service `service_id` that are live in the block of the answer, every page
/// of them: the leases the service runs in now.
pub async fn live_bindings(chain: &ChainRead, service_id: u64) -> Result<Vec<Binding>, ChainError> {
    let entries = chain
        .query_every_page(
            BINDINGS,
            |pagination| QueryBindingsRequest {
                service_id,
                pagination: Some(pagination),
            },
            |response| (response.entries, response.pagination),
        )
        .await?;

    Ok(entries
        .into_iter()
        .filter(|entry| entry.live)
        .filter_map(|entry| entry.binding)
        .collect())
}
