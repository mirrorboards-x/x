//! The queries of the identity module this router asks, each declared once with its types
//! (decision X-9), and the module's refusals it turns into its own codes.

use aura_chain_sdk::aura::identity::v1::{
    QueryIdentitiesByControlKeyRequest, QueryIdentitiesByControlKeyResponse,
    QueryIdentityByActiveKeyRequest, QueryIdentityByActiveKeyResponse, QueryIdentityByNameRequest,
    QueryIdentityByNameResponse, QueryNamePriceRequest, QueryNamePriceResponse,
};
use x_ports::chain::{ChainRefusal, QueryMethod};

pub const IDENTITY_BY_NAME: QueryMethod<QueryIdentityByNameRequest, QueryIdentityByNameResponse> =
    QueryMethod::new("/aura.identity.v1.Query/IdentityByName");

pub const IDENTITY_BY_ACTIVE_KEY: QueryMethod<
    QueryIdentityByActiveKeyRequest,
    QueryIdentityByActiveKeyResponse,
> = QueryMethod::new("/aura.identity.v1.Query/IdentityByActiveKey");

pub const IDENTITIES_BY_CONTROL_KEY: QueryMethod<
    QueryIdentitiesByControlKeyRequest,
    QueryIdentitiesByControlKeyResponse,
> = QueryMethod::new("/aura.identity.v1.Query/IdentitiesByControlKey");

pub const NAME_PRICE: QueryMethod<QueryNamePriceRequest, QueryNamePriceResponse> =
    QueryMethod::new("/aura.identity.v1.Query/NamePrice");

/// The codespace of the identity module.
pub const CODESPACE: &str = "identity";

/// `ErrIdentityNotFound` of the identity module.
pub const IDENTITY_NOT_FOUND: u32 = 2;

/// `ErrInvalidName` of the identity module.
pub const INVALID_NAME: u32 = 3;

/// `ErrNameTaken` of the identity module.
pub const NAME_TAKEN: u32 = 4;

/// `ErrKeyInUse` of the identity module: a key is the active key of one identity at most.
pub const KEY_IN_USE: u32 = 5;

/// Whether the chain answered that the identity does not exist: the SDK's "key not found" of a
/// query, or the module's own code.
pub fn is_identity_not_found(refusal: &ChainRefusal) -> bool {
    refusal.is_not_found() || refusal.is(CODESPACE, IDENTITY_NOT_FOUND)
}
