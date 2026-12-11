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
    /// Where the key signs. The call flow refuses a key for another chain before anything is
    /// sent.
    pub signs_for: SignsFor,
    /// The scope of a delegated key (decision X-29): the identity whose active key it acts for
    /// and the types of messages it may send; `null` for any other key.
    pub delegation: Option<Delegation>,
}

/// What a delegated key may do, as its signer lists it. Whom it acts for, the identity's current
/// active key, and which grants it holds, the chain says.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = KeyDelegation)]
pub struct Delegation {
    /// The name of the identity whose active key it acts for, e.g. `acme`.
    pub identity: String,
    /// The types of messages it may carry in its `MsgExec`, e.g.
    /// `/aura.service.v1.MsgCreateService`.
    pub messages: Vec<String>,
    /// The types of messages its `MsgHostingExec` may execute with the hosting account (ID-74);
    /// empty without `MsgHostingExec` among `messages`.
    pub hosting_exec_messages: Vec<String>,
}

/// Where a key signs, one of three kinds.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = KeySignsFor)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SignsFor {
    /// Every chain.
    EveryChain,
    /// The chains of networks of the kind `local` only, as the localnet keys do.
    LocalNetworks,
    /// The chain `chain_id` only, as a vault's key does.
    Chain { chain_id: String },
}

impl From<&x_ports::signer::SignsFor> for SignsFor {
    fn from(signs_for: &x_ports::signer::SignsFor) -> Self {
        match signs_for {
            x_ports::signer::SignsFor::EveryChain => Self::EveryChain,
            x_ports::signer::SignsFor::LocalNetworks => Self::LocalNetworks,
            x_ports::signer::SignsFor::Chain(chain_id) => Self::Chain {
                chain_id: chain_id.clone(),
            },
        }
    }
}

#[derive(Debug, OperationError)]
pub enum Error {}

/// The keys the host's signer port holds, each with where it signs and, for a delegated key,
/// its scope. The list never leaves this computer: it reaches no network.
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
            signs_for: SignsFor::from(&key.signs_for),
            delegation: key.delegation.map(|delegation| Delegation {
                identity: delegation.identity,
                messages: delegation.messages,
                hosting_exec_messages: delegation.hosting_exec_messages,
            }),
        })
        .collect();

    Ok(Response { keys })
}
