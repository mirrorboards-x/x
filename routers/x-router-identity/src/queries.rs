//! The queries of the identity module this router asks, and the bank's spendable balance of the
//! controller that pays a key replacement, each declared once with its types
//! (decision X-9), and the module's refusals it turns into its own codes. `IdentityByName`,
//! `IdentityByActiveKey` and `identity not found`, which other layers read too, are declared once
//! in `x_ports::chain::identity`.

use aura_chain_sdk::aura::identity::v1::{
    QueryIdentitiesByControlKeyRequest, QueryIdentitiesByControlKeyResponse, QueryIdentityRequest,
    QueryIdentityResponse, QueryNamePriceRequest, QueryNamePriceResponse,
};
use aura_chain_sdk::cosmos::bank::v1beta1::{
    QuerySpendableBalanceByDenomRequest, QuerySpendableBalanceByDenomResponse,
};
use x_ports::chain::identity::{CODESPACE, IDENTITY_NOT_FOUND};
use x_ports::chain::{ChainRefusal, QueryMethod, RegisteredError};

pub const IDENTITY: QueryMethod<QueryIdentityRequest, QueryIdentityResponse> =
    QueryMethod::new("/aura.identity.v1.Query/Identity");

pub const IDENTITIES_BY_CONTROL_KEY: QueryMethod<
    QueryIdentitiesByControlKeyRequest,
    QueryIdentitiesByControlKeyResponse,
> = QueryMethod::new("/aura.identity.v1.Query/IdentitiesByControlKey");

/// What an account may spend of one denomination: its balance less what vesting still locks.
pub const SPENDABLE_BALANCE: QueryMethod<
    QuerySpendableBalanceByDenomRequest,
    QuerySpendableBalanceByDenomResponse,
> = QueryMethod::new("/cosmos.bank.v1beta1.Query/SpendableBalanceByDenom");

pub const NAME_PRICE: QueryMethod<QueryNamePriceRequest, QueryNamePriceResponse> =
    QueryMethod::new("/aura.identity.v1.Query/NamePrice");

const fn error(code: u32, description: &'static str) -> RegisteredError {
    RegisteredError {
        codespace: CODESPACE,
        code,
        description,
    }
}

/// The errors of the identity module, as its `types/errors.go` registers them; the first,
/// `identity not found`, is [`IDENTITY_NOT_FOUND`] of the framework, which reads it too.
pub const INVALID_NAME: RegisteredError = error(3, "invalid name");
pub const NAME_TAKEN: RegisteredError = error(4, "name taken");
pub const KEY_IN_USE: RegisteredError = error(5, "key in use");
pub const NOT_ALLOWED: RegisteredError = error(6, "not allowed");
pub const NOT_TOP_LEVEL: RegisteredError = error(7, "not a top-level identity");
pub const NOT_OWNED: RegisteredError = error(8, "identity has no owner");
pub const IDENTITY_DISABLED: RegisteredError = error(9, "identity disabled");
pub const IDENTITY_NOT_DISABLED: RegisteredError = error(10, "identity not disabled");
pub const IDENTITY_DELETED: RegisteredError = error(11, "identity deleted");
pub const IDENTITY_HOLDS_OBJECTS: RegisteredError = error(12, "identity holds objects");
pub const NO_KEY_OFFER: RegisteredError = error(13, "no key offer");
pub const NOT_VERIFIER: RegisteredError = error(14, "not a verifier for the kind");
pub const INVALID_KIND: RegisteredError = error(15, "invalid kind");
pub const INVALID_CONTENT_HASH: RegisteredError = error(16, "invalid content hash");
pub const ATTESTATION_NOT_FOUND: RegisteredError = error(17, "attestation not found");
pub const VERIFIER_NOT_FOUND: RegisteredError = error(18, "verifier not found");
pub const INVALID_PARAMS: RegisteredError = error(19, "invalid params");
pub const INVALID_KEY_ROLE: RegisteredError = error(20, "invalid key role");

/// The one table of the identity module's errors: a refusal is mapped through it
/// ([`ChainRefusal::registered_in`]).
pub const ERRORS: &[RegisteredError] = &[
    IDENTITY_NOT_FOUND,
    INVALID_NAME,
    NAME_TAKEN,
    KEY_IN_USE,
    NOT_ALLOWED,
    NOT_TOP_LEVEL,
    NOT_OWNED,
    IDENTITY_DISABLED,
    IDENTITY_NOT_DISABLED,
    IDENTITY_DELETED,
    IDENTITY_HOLDS_OBJECTS,
    NO_KEY_OFFER,
    NOT_VERIFIER,
    INVALID_KIND,
    INVALID_CONTENT_HASH,
    ATTESTATION_NOT_FOUND,
    VERIFIER_NOT_FOUND,
    INVALID_PARAMS,
    INVALID_KEY_ROLE,
];

/// Whether the chain answered that the identity does not exist: the SDK's "key not found" of a
/// query, or the module's own error.
pub fn is_identity_not_found(refusal: &ChainRefusal) -> bool {
    refusal.is_not_found() || refusal.registered_in(ERRORS) == Some(&IDENTITY_NOT_FOUND)
}
