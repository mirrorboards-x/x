use aura_chain_sdk::aura::identity::v1::{
    MsgCreateIdentity, MsgCreateIdentityResponse, QueryIdentityByActiveKeyRequest,
    QueryIdentityByNameRequest,
};
use korea_core::neutral::{OperationError, OperationRequest, PlanDigest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{Address, CallContext, DecimalString, Failure, Transaction};
use x_ports::chain::{ChainError, ChainRead, TxMessage};

use crate::ports::IdentityPorts;
use crate::queries::{
    ERRORS, IDENTITY_BY_ACTIVE_KEY, IDENTITY_BY_NAME, INVALID_NAME, KEY_IN_USE, NAME_TAKEN,
    is_identity_not_found,
};
use crate::routes::_query::create::planned;

/// The command and its plan take this request.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = IdentityCreateRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The new identity's name, e.g. `acme`; the chain decides which names are valid.
    #[word]
    pub name: String,
    /// The identity's active key, `aura1…`; without it, the acting key's own address, which
    /// the chain accepts at once (ID-47).
    pub active_key: Option<String>,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

/// The identity created.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = IdentityCreateResponse)]
pub struct Response {
    /// The new identity's number on the chain.
    pub id: DecimalString,
    pub name: String,
    /// The transaction that created it.
    pub transaction: Transaction,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The active key is no account address of Aura.
    #[refusal(bad_request, code = "address_invalid", message = "{reason}")]
    AddressInvalid { reason: String },

    /// The chain takes no identity of this name.
    #[refusal(bad_request, code = "name_invalid", message = "the chain takes no identity named {name}: {log}")]
    NameInvalid { name: String, log: String },

    /// Another identity has the name.
    #[refusal(conflict, code = "name_taken", message = "an identity is named {name} already")]
    NameTaken { name: String },

    /// The active key is the active key of another identity; a key acts for one identity.
    #[refusal(
        conflict,
        code = "active_key_in_use",
        message = "{active_key} is the active key of another identity already, and a key acts for one identity"
    )]
    ActiveKeyInUse { active_key: String },
}

/// The message of a request: the acting key is the control key, and the active key the one
/// named or the same address.
pub(crate) fn message_of(context: &CallContext, request: &Request) -> Result<MsgCreateIdentity, Refused<Error>> {
    let control_key = context.required_actor()?.address();
    let active_key = match &request.active_key {
        Some(active_key) => Address::parse(active_key).map_err(|reason| Error::AddressInvalid { reason })?,
        None => control_key.clone(),
    };

    Ok(MsgCreateIdentity {
        control_key: control_key.to_string(),
        name: request.name.clone(),
        active_key: active_key.to_string(),
    })
}

/// Refuses a name another identity has and an active key another identity acts with, before
/// anything is signed.
pub(crate) async fn refuse_what_is_taken(
    context: &CallContext,
    chain: &ChainRead,
    message: &MsgCreateIdentity,
) -> Result<(), Refused<Error>> {
    let query = QueryIdentityByNameRequest {
        name: message.name.clone(),
    };
    match chain.query(context, IDENTITY_BY_NAME, &query).await {
        Ok(_) => {
            return Err(Error::NameTaken {
                name: message.name.clone(),
            }
            .into());
        }
        Err(ChainError::Refused(refusal)) if is_identity_not_found(&refusal) => {}
        Err(error) => return Err(Failure::from(error).into()),
    }

    let query = QueryIdentityByActiveKeyRequest {
        address: message.active_key.clone(),
    };
    match chain.query(context, IDENTITY_BY_ACTIVE_KEY, &query).await {
        Ok(_) => Err(Error::ActiveKeyInUse {
            active_key: message.active_key.clone(),
        }
        .into()),
        Err(ChainError::Refused(refusal)) if is_identity_not_found(&refusal) => Ok(()),
        Err(error) => Err(Failure::from(error).into()),
    }
}

/// The module's refusals of a creation as the router's own codes, through the module's table of
/// errors; any other stays `chain_refused`.
pub(crate) fn refusal_of(error: ChainError, message: &MsgCreateIdentity) -> Refused<Error> {
    let ChainError::Refused(refusal) = error else {
        return Failure::from(error).into();
    };

    match refusal.registered_in(ERRORS) {
        Some(&KEY_IN_USE) => Error::ActiveKeyInUse {
            active_key: message.active_key.clone(),
        }
        .into(),
        Some(&NAME_TAKEN) => Error::NameTaken {
            name: message.name.clone(),
        }
        .into(),
        Some(&INVALID_NAME) => Error::NameInvalid {
            name: message.name.clone(),
            log: refusal.log,
        }
        .into(),
        _ => Failure::from(ChainError::Refused(refusal)).into(),
    }
}

/// Creates a top-level identity: the acting key signs `MsgCreateIdentity` as its control key
/// and pays the name's price, the deposit and the fee. The command computes its plan as the
/// plan query does and signs the fee that plan shows; with the digest of the plan the person
/// saw, a plan that changed since is `plan_changed` and nothing is signed. With an active key
/// of its own address the identity can act at once; another active key waits for its owner to
/// accept it.
#[operation(summary = "Create an identity controlled by the acting key", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &IdentityPorts,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let planned = planned(context, &ports.chain.reading(), &request).await?;
    refuse_a_changed_plan(&planned.plan, request.plan_digest.as_ref())?;

    let submitted = ports
        .chain
        .submit(
            context,
            vec![TxMessage::of(&planned.message)],
            &planned.estimate,
        )
        .await
        .map_err(|error| refusal_of(error, &planned.message))?;
    let created: MsgCreateIdentityResponse = submitted.response(0)?;

    Ok(Response {
        id: DecimalString::from(created.identity_id),
        name: request.name,
        transaction: submitted.transaction()?,
    })
}
