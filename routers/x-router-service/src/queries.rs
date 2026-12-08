//! The queries of the identity and service modules this router asks, each declared once with
//! its types (decision X-9), and the modules' refusals it turns into its own codes.

use aura_chain_sdk::aura::identity::v1::{QueryIdentityByNameRequest, QueryIdentityByNameResponse};
use aura_chain_sdk::aura::service::v1::{
    QueryParamsRequest, QueryParamsResponse, QueryServiceByAddressRequest,
    QueryServiceByAddressResponse, QueryServicesByIdentityRequest, QueryServicesByIdentityResponse,
};
use x_ports::chain::{ChainRefusal, QueryMethod};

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

/// `ErrServiceNotFound` of the service module.
pub const SERVICE_NOT_FOUND: u32 = 2;

/// `ErrInvalidName` of the service module: an invalid name or address.
pub const INVALID_NAME: u32 = 3;

/// `ErrServiceNameTaken` of the service module.
pub const NAME_TAKEN: u32 = 4;

/// `ErrInvalidServiceKind` of the service module.
pub const INVALID_KIND: u32 = 5;

/// `ErrNotAllowed` of the service module.
pub const NOT_ALLOWED: u32 = 7;

/// The codespace of the identity module and its `ErrIdentityNotFound`.
pub const IDENTITY_CODESPACE: &str = "identity";
pub const IDENTITY_NOT_FOUND: u32 = 2;

/// Whether the chain answered that the object asked for does not exist.
pub fn is_not_found(refusal: &ChainRefusal) -> bool {
    refusal.is_not_found()
        || refusal.is(CODESPACE, SERVICE_NOT_FOUND)
        || refusal.is(IDENTITY_CODESPACE, IDENTITY_NOT_FOUND)
}
