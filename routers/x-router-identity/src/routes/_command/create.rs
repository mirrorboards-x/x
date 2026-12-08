use aura_chain_sdk::aura::identity::v1::{
    KeyRole, MsgAcceptKey, MsgCreateIdentity, MsgCreateIdentityResponse,
    QueryIdentityByActiveKeyRequest, QueryIdentityByNameRequest,
};
use korea_core::neutral::{OperationError, OperationRequest, PlanDigest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{CallContext, DecimalString, Failure, KeyLabel, Transaction};
use x_ports::chain::{Chain, ChainError, ChainRead, TxMessage};
use x_ports::signer::{KeyInfo, SignerRead};

use crate::ports::IdentityPorts;
use crate::queries::{
    ERRORS, IDENTITY_BY_ACTIVE_KEY, IDENTITY_BY_NAME, INVALID_NAME, KEY_IN_USE, NAME_TAKEN,
    is_identity_not_found,
};
use crate::routes::_query::create::{PlannedAcceptance, planned};

/// The gas limit of the second transaction, the active key's `MsgAcceptKey`. It is fixed, since
/// nothing can simulate that transaction before the first is in a block (the identity does not
/// exist yet, and the active key may have no account), and the fee a plan shows is the fee
/// signed.
///
/// Measured on `aura-local-1` on 2026-12-08, as the first transaction of a fresh account (its
/// public key set, its signature checked), for names of 11 and 30 characters: the block used
/// 72148 and 72775 gas, and the simulation times the adjustment 1.5 asked for 84146 and 85457.
/// The limit is about 2.7 times the gas used and 2.3 times the gas asked for.
pub const ACCEPTANCE_GAS_LIMIT: u64 = 200_000;

/// The command and its plan take this request.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = IdentityCreateRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The new identity's name, e.g. `acme`; the chain decides which names are valid.
    #[word]
    pub name: String,
    /// The label of the signer's key that becomes the identity's active key, e.g.
    /// `acme_active`. Without it, or with a label of the acting key itself, the active key is
    /// the acting key, accepted at once (ID-47); another key accepts its offer in a second
    /// transaction, signed by itself.
    pub active_key: Option<String>,
    /// What the control key sends another active key for its own later transactions, in the
    /// network's fee denomination, e.g. `1000000`; beyond the fee of its acceptance, which is
    /// always sent. Without it, nothing more.
    pub active_key_funds: Option<DecimalString>,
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
    /// The transaction that created it, signed by the acting key.
    pub transaction: Transaction,
    /// The transaction in which another active key accepted its offer, signed by itself;
    /// `null` when the acting key is the active key.
    pub acceptance: Option<Transaction>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The active key is no key label.
    #[refusal(bad_request, code = "key_label_invalid", message = "{reason}")]
    KeyLabelInvalid { reason: String },

    /// The funds of the active key are no amount, or there is no other active key to send them.
    #[refusal(bad_request, code = "active_key_funds_invalid", message = "{reason}")]
    ActiveKeyFundsInvalid { reason: String },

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

    /// The identity exists, and the simulation of the active key's acceptance asks for more gas
    /// than the fixed limit the plan showed; nothing was signed by the active key.
    #[refusal(
        conflict,
        code = "acceptance_gas_over_limit",
        message = "the identity {name} exists, and its active key {label} did not accept it: the acceptance asks for {gas} gas, more than the limit of {limit} the plan showed, so the key signed nothing; `x identity key accept {name} --key {label}` finishes it"
    )]
    AcceptanceGasOverLimit {
        name: String,
        label: String,
        gas: u64,
        limit: u64,
    },

    /// The identity exists, and its active key did not accept its offer.
    #[refusal(
        conflict,
        code = "active_key_not_accepted",
        message = "the identity {name} exists, and its active key {label} did not accept it: {cause}; `x identity key accept {name} --key {label}` finishes it"
    )]
    ActiveKeyNotAccepted {
        name: String,
        label: String,
        cause: String,
    },
}

/// The other key a request names as the active key, through the signer: `None` without one and
/// for a label of the acting key itself (the same public key).
pub(crate) async fn other_active_key(
    context: &CallContext,
    signer: &dyn SignerRead,
    request: &Request,
) -> Result<Option<KeyInfo>, Refused<Error>> {
    let acting = context.required_actor()?;
    let Some(label) = &request.active_key else {
        return Ok(None);
    };
    let label = KeyLabel::parse(label).map_err(|reason| Error::KeyLabelInvalid { reason })?;
    let key = signer.key(&label).await?;

    Ok(Some(key).filter(|key| key.public_key != acting.public_key))
}

/// The funds a request sends another active key beyond the fee of its acceptance: 0 without
/// them; `active_key_funds_invalid` for a negative amount and for funds without another active
/// key.
pub(crate) fn active_key_funds_of(
    request: &Request,
    other_active_key: Option<&KeyInfo>,
) -> Result<u128, Refused<Error>> {
    let Some(funds) = &request.active_key_funds else {
        return Ok(0);
    };
    if other_active_key.is_none() {
        return Err(Error::ActiveKeyFundsInvalid {
            reason: "funds go only to an active key other than the acting key, which accepts \
                     its offer in a second transaction"
                .to_owned(),
        }
        .into());
    }

    funds.as_str().parse::<u128>().map_err(|_| {
        Error::ActiveKeyFundsInvalid {
            reason: format!("{funds} is no amount: a whole number of the fee denomination, at least 0"),
        }
        .into()
    })
}

/// The creation's message: the acting key is the control key, and the active key the other key
/// or the same address.
pub(crate) fn message_of(
    context: &CallContext,
    request: &Request,
    other_active_key: Option<&KeyInfo>,
) -> Result<MsgCreateIdentity, Refused<Error>> {
    let control_key = context.required_actor()?.address();
    let active_key = match other_active_key {
        Some(key) => key.public_key.address(),
        None => control_key.clone(),
    };

    Ok(MsgCreateIdentity {
        control_key: control_key.to_string(),
        name: request.name.clone(),
        active_key: active_key.to_string(),
    })
}

/// The active key's acceptance of its offer, which it signs itself.
pub(crate) fn acceptance_of(message: &MsgCreateIdentity) -> MsgAcceptKey {
    MsgAcceptKey {
        key: message.active_key.clone(),
        name: message.name.clone(),
        role: KeyRole::Active as i32,
    }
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
/// plan query does and signs the fees that plan shows; with the digest of the plan the person
/// saw, a plan that changed since is `plan_changed` and nothing is signed.
///
/// With the acting key as the active key the identity acts at once, in one transaction. Another
/// active key, a key of the signer named by its label, takes two: the first also sends it the
/// fee of its acceptance and the funds asked for, which create its account, and in the second,
/// once the first is in a block, it accepts its offer with its own signature. When the second
/// fails, the identity exists, and the error says how to finish it.
#[operation(summary = "Create an identity controlled by the acting key", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &IdentityPorts,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let planned = planned(context, &ports.chain.reading(), ports.signer.as_ref(), &request).await?;
    refuse_a_changed_plan(&planned.plan, request.plan_digest.as_ref())?;
    let acting = context.required_actor()?;

    let submitted = ports
        .chain
        .submit(
            context,
            &acting.public_key,
            planned.messages,
            &planned.estimate,
        )
        .await
        .map_err(|error| refusal_of(error, &planned.message))?;

    let acceptance = match planned.acceptance {
        Some(acceptance) => Some(accept(context, &ports.chain, &request.name, acceptance).await?),
        None => None,
    };
    let created: MsgCreateIdentityResponse = submitted.response(0)?;

    Ok(Response {
        id: DecimalString::from(created.identity_id),
        name: request.name,
        transaction: submitted.transaction()?,
        acceptance,
    })
}

/// The second transaction: the active key accepts its offer with the gas and fee of the plan.
/// It is simulated first, now that the identity and the key's account exist; when the
/// simulation asks for more gas than the plan's fixed limit, the key signs nothing. Every way
/// it ends without a block is an error that says how to finish it.
async fn accept(
    context: &CallContext,
    chain: &Chain,
    name: &str,
    acceptance: PlannedAcceptance,
) -> Result<Transaction, Refused<Error>> {
    let label = acceptance.key.label.to_string();
    let not_accepted = |failure: Failure| -> Refused<Error> {
        Error::ActiveKeyNotAccepted {
            name: name.to_owned(),
            label: label.clone(),
            cause: format!("{}: {}", failure.code, failure.message),
        }
        .into()
    };
    let messages = vec![TxMessage::of(&acceptance.message)];

    let simulated = chain
        .reading()
        .estimate(context, &acceptance.key.public_key, &messages)
        .await
        .map_err(|error| not_accepted(error.into()))?;
    if simulated.gas_wanted > acceptance.estimate.gas_wanted {
        return Err(Error::AcceptanceGasOverLimit {
            name: name.to_owned(),
            label: label.clone(),
            gas: simulated.gas_wanted,
            limit: acceptance.estimate.gas_wanted,
        }
        .into());
    }

    let submitted = chain
        .submit(
            context,
            &acceptance.key.public_key,
            messages,
            &acceptance.estimate,
        )
        .await
        .map_err(|error| not_accepted(error.into()))?;

    submitted.transaction().map_err(not_accepted)
}
