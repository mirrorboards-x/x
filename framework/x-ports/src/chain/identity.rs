//! The identity module of Aura where more than one layer of `x` reads it: the framework reads the
//! active key a delegated key acts for (decision X-29), the routers `identity` and `grant` read
//! whose active key a key is, and the substitute node answers the same queries and error. Each is declared here once, in the lowest layer
//! that needs it.

use aura_chain_sdk::aura::identity::v1::{
    Identity, QueryAttestationsBySubjectRequest, QueryAttestationsBySubjectResponse,
    QueryIdentityByActiveKeyRequest, QueryIdentityByActiveKeyResponse, QueryIdentityByNameRequest,
    QueryIdentityByNameResponse, QueryIdentityRequest, QueryIdentityResponse,
};

use x_core::{Address, Failure};

use super::{ChainError, ChainRead, QueryMethod, RegisteredError};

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

/// The attestations of an identity, valid or not, in pages.
pub const ATTESTATIONS_BY_SUBJECT: QueryMethod<
    QueryAttestationsBySubjectRequest,
    QueryAttestationsBySubjectResponse,
> = QueryMethod::new("/aura.identity.v1.Query/AttestationsBySubject");

/// The module's error of a missing identity (`identity/types/errors.go`).
pub const IDENTITY_NOT_FOUND: RegisteredError = RegisteredError {
    codespace: CODESPACE,
    code: 2,
    description: "identity not found",
};

/// The identity whose active key `key` is, or `None` when it is the active key of none.
pub async fn identity_acting_as(
    chain: &ChainRead,
    key: &Address,
) -> Result<Option<Identity>, Failure> {
    let query = QueryIdentityByActiveKeyRequest {
        address: key.to_string(),
    };

    match chain.query(IDENTITY_BY_ACTIVE_KEY, &query).await {
        Ok(found) => Ok(found.identity),
        Err(ChainError::Refused(refusal))
            if refusal.is_not_found() || refusal.registered_in(&[IDENTITY_NOT_FOUND]).is_some() =>
        {
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

/// The hosting account of the top-level identity `identity_id` (aura-spec ID-73): the plain
/// account, no module account, that `MsgHostingExec` executes its messages with and no key holds.
pub fn hosting_account(identity_id: u64) -> Address {
    Address::from_bytes(&aura_chain_sdk::identity::hosting_account_address(
        identity_id,
    ))
}

/// The identifier of the organization of `identity`: its own for a top-level identity, its
/// owner's for an identity in a namespace.
pub fn organization_id(identity: &Identity) -> u64 {
    match identity.owner_id {
        0 => identity.id,
        owner_id => owner_id,
    }
}

/// The hosting account of the organization of `identity` (aura-spec SV-38, SV-9): its own for a
/// top-level identity, its owner's for an identity in a namespace, which has none. The chain
/// takes the deposits of the services of the organization from it and returns them to it.
pub fn organization_hosting_account(identity: &Identity) -> Address {
    hosting_account(organization_id(identity))
}

/// Whether `text` is a label of ID-25: 1 to 32 characters `a-z`, `0-9` and `-`, starting with a
/// letter, not ending with `-` and without `--`.
pub fn is_label(text: &str) -> bool {
    let bytes = text.as_bytes();

    (1..=32).contains(&bytes.len())
        && bytes[0].is_ascii_lowercase()
        && bytes[bytes.len() - 1] != b'-'
        && !text.contains("--")
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

/// Whether `name` is a top-level name: one label of 3 to 32 characters (ID-25).
pub fn is_top_level_name(name: &str) -> bool {
    name.len() >= 3 && is_label(name)
}

/// The kinds of the attestations of the identity `subject_id` that are valid in the block of the
/// answer, e.g. `security.assisted` (ID-53), every page of them.
pub async fn valid_attestation_kinds(
    chain: &ChainRead,
    subject_id: u64,
) -> Result<Vec<String>, ChainError> {
    let entries = chain
        .query_every_page(
            ATTESTATIONS_BY_SUBJECT,
            |pagination| QueryAttestationsBySubjectRequest {
                subject_id,
                pagination: Some(pagination),
            },
            |response| (response.entries, response.pagination),
        )
        .await?;

    Ok(entries
        .into_iter()
        .filter(|entry| entry.valid)
        .filter_map(|entry| entry.attestation)
        .map(|attestation| attestation.kind)
        .collect())
}
