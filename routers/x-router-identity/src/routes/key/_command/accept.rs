use aura_chain_sdk::aura::identity::v1::{
    Identity as ChainIdentity, KeyRole, MsgAcceptKey, QueryIdentityByActiveKeyRequest,
    QueryIdentityByNameRequest,
};
use korea_core::neutral::{OperationError, OperationRequest, PlanDigest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{CallContext, Failure, Transaction};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::{ChainError, ChainRead};

use crate::ports::IdentityPorts;
use crate::queries::{
    ERRORS, IDENTITY_BY_ACTIVE_KEY, IDENTITY_BY_NAME, IDENTITY_NOT_FOUND, KEY_IN_USE,
    NO_KEY_OFFER, is_identity_not_found,
};
use crate::routes::key::_query::accept::planned;

/// The command and its plan take this request.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = IdentityKeyAcceptRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The name of the identity that offered the acting key a role, e.g. `acme`.
    #[word]
    pub name: String,
    /// The digest of the plan the person saw; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

/// The offers accepted.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = IdentityKeyAcceptResponse)]
pub struct Response {
    pub name: String,
    /// The roles the acting key took, `active` and `control`, in the order it accepted them.
    pub roles: Vec<String>,
    /// The transaction that accepted them, signed by the acting key.
    pub transaction: Transaction,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// No identity has this name.
    #[refusal(not_found, code = "identity_not_found", message = "no identity is named {name}")]
    IdentityNotFound { name: String },

    /// The identity offers the acting key no role, or its offer no longer counts.
    #[refusal(
        not_found,
        code = "key_offer_not_found",
        message = "the identity {name} offers {key} no key role: {reason}"
    )]
    KeyOfferNotFound {
        name: String,
        key: String,
        reason: String,
    },

    /// The acting key is the active key of another identity; a key acts for one identity.
    #[refusal(
        conflict,
        code = "active_key_in_use",
        message = "{active_key} is the active key of another identity already, and a key acts for one identity"
    )]
    ActiveKeyInUse { active_key: String },
}

/// An offer the acting key accepts: its role, as the contract names it, and the message that
/// accepts it.
pub(crate) struct Accepted {
    pub role: &'static str,
    pub message: MsgAcceptKey,
}

/// The messages that accept every offer the identity of a request makes to the acting key: the
/// active key first, then the control key, since an offer counts only while its issuer still
/// controls the identity (ID-51). `identity_not_found` without the identity,
/// `key_offer_not_found` without an offer, and `active_key_in_use` when the acting key acts for
/// another identity, before anything is signed.
pub(crate) async fn checked_messages(
    context: &CallContext,
    chain: &ChainRead,
    request: &Request,
) -> Result<Vec<Accepted>, Refused<Error>> {
    let key = context.required_actor()?.address().to_string();

    let query = QueryIdentityByNameRequest {
        name: request.name.clone(),
    };
    let identity: ChainIdentity = match chain.query(context, IDENTITY_BY_NAME, &query).await {
        Ok(found) => found
            .identity
            .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no identity"))?,
        Err(ChainError::Refused(refusal)) if is_identity_not_found(&refusal) => {
            return Err(Error::IdentityNotFound {
                name: request.name.clone(),
            }
            .into());
        }
        Err(error) => return Err(Failure::from(error).into()),
    };

    let accepted: Vec<Accepted> = [
        ("active", KeyRole::Active, &identity.pending_active_key),
        ("control", KeyRole::Control, &identity.pending_control_key),
    ]
    .into_iter()
    .filter(|(_, _, offered)| **offered == key)
    .map(|(name, role, _)| Accepted {
        role: name,
        message: MsgAcceptKey {
            key: key.clone(),
            name: request.name.clone(),
            role: role as i32,
        },
    })
    .collect();
    if accepted.is_empty() {
        return Err(Error::KeyOfferNotFound {
            name: request.name.clone(),
            key,
            reason: "no pending offer names it".to_owned(),
        }
        .into());
    }

    let accepts_active = accepted
        .iter()
        .any(|offer| offer.message.role == KeyRole::Active as i32);
    if accepts_active {
        let query = QueryIdentityByActiveKeyRequest {
            address: key.clone(),
        };
        match chain.query(context, IDENTITY_BY_ACTIVE_KEY, &query).await {
            Ok(_) => return Err(Error::ActiveKeyInUse { active_key: key }.into()),
            Err(ChainError::Refused(refusal)) if is_identity_not_found(&refusal) => {}
            Err(error) => return Err(Failure::from(error).into()),
        }
    }

    Ok(accepted)
}

/// The module's refusals of an acceptance as the router's own codes, through the module's table
/// of errors; any other stays `chain_refused`.
pub(crate) fn refusal_of(error: ChainError, request: &Request, key: &str) -> Refused<Error> {
    let ChainError::Refused(refusal) = error else {
        return Failure::from(error).into();
    };

    match refusal.registered_in(ERRORS) {
        Some(&NO_KEY_OFFER) => Error::KeyOfferNotFound {
            name: request.name.clone(),
            key: key.to_owned(),
            reason: refusal.log,
        }
        .into(),
        Some(&KEY_IN_USE) => Error::ActiveKeyInUse {
            active_key: key.to_owned(),
        }
        .into(),
        Some(&IDENTITY_NOT_FOUND) => Error::IdentityNotFound {
            name: request.name.clone(),
        }
        .into(),
        _ => Failure::from(ChainError::Refused(refusal)).into(),
    }
}

/// Accepts every key role the identity of a name offers the acting key, active and control, in
/// one transaction it signs; it finishes a creation whose active key did not accept at once.
/// The command computes its plan as the plan query does and signs the fee that plan shows; with
/// the digest of the plan the person saw, a plan that changed since is `plan_changed` and
/// nothing is signed.
#[operation(summary = "Accept the key roles an identity offers the acting key", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &IdentityPorts,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let planned = planned(context, &ports.chain.reading(), &request).await?;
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
        .map_err(|error| refusal_of(error, &request, &planned.plan.key))?;

    Ok(Response {
        name: request.name,
        roles: planned.plan.roles,
        transaction: submitted.transaction()?,
    })
}
