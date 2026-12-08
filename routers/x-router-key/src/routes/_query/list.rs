use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::CallContext;

use crate::ports::KeyPortsRead;

/// `key list` takes no field.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = KeyListRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {}

/// The keys of the signer, in the order of their labels.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = KeyListResponse)]
pub struct Response {
    pub keys: Vec<Key>,
}

/// One key of the signer.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = Key)]
pub struct Key {
    /// The label a person points at the key with, e.g. `tenant`.
    pub label: String,
    /// The compressed secp256k1 public key, hex: what identifies the key.
    pub public_key: String,
    /// The account address of the key, `aura1…`.
    pub address: String,
    /// Where the key signs: `every_chain`, `local_networks` (the chains of networks of the kind
    /// `local`, as the localnet keys do) or `chain` (only the chain `chain_id`, as a vault's
    /// key does). The call flow refuses a key for another chain before anything is sent.
    pub signs_for: String,
    /// The one chain of a key that signs for `chain`; `null` for the other bindings.
    pub chain_id: Option<String>,
}

#[derive(Debug, OperationError)]
pub enum Error {}

/// The keys the host's signer port holds. The list never leaves this computer: it reaches no
/// network.
#[operation(
    summary = "List the keys this host signs with",
    identity = "none",
    network = "none",
    presentation(list = "keys", name = "label")
)]
pub async fn handler(
    _context: &CallContext,
    ports: &KeyPortsRead,
    _request: Request,
) -> Result<Response, Refused<Error>> {
    let keys = ports
        .signer
        .keys()
        .await?
        .into_iter()
        .map(|key| Key {
            label: key.label.to_string(),
            public_key: key.public_key.to_hex(),
            address: key.public_key.address().to_string(),
            signs_for: key.signs_for.name().to_owned(),
            chain_id: key.signs_for.chain_id().map(str::to_owned),
        })
        .collect();

    Ok(Response { keys })
}
