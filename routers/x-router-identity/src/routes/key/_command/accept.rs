use aura_chain_sdk::aura::identity::v1::{
    Identity as ChainIdentity, KeyRole, MsgAcceptKey, QueryIdentityByActiveKeyRequest,
    QueryIdentityByNameRequest, QueryIdentityRequest, TransferMode,
};
use korea_core::neutral::{OperationError, OperationRequest, PlanDigest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::plan::refuse_a_changed_plan;
use x_core::{CallContext, Failure, Transaction};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::identity::{IDENTITY_BY_ACTIVE_KEY, IDENTITY_BY_NAME, IDENTITY_NOT_FOUND};
use x_ports::chain::{ChainError, ChainRead};

use crate::identity::Role;
use crate::ports::IdentityPorts;
use crate::queries::{ERRORS, IDENTITY, KEY_IN_USE, NO_KEY_OFFER, is_identity_not_found};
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
    #[refusal(
        not_found,
        code = "identity_not_found",
        message = "no identity is named {name}"
    )]
    IdentityNotFound { name: String },

    /// The identity has no offer this command accepts for the acting key: no offer names it, or
    /// every offer that does was made by a key that no longer controls the identity (ID-51), or
    /// offers the active key to a key that is the active key of another identity, or is a
    /// transfer offer in the mode `WHOLE` or `IDENTITY`, which `x identity transfer accept`
    /// accepts (X-46).
    #[refusal(
        not_found,
        code = "key_offer_not_found",
        message = "the identity {name} has no offer {key} accepts with this command: {reason}"
    )]
    KeyOfferNotFound {
        name: String,
        key: String,
        reason: String,
    },

    /// The acting key is the active key of another identity; a key acts for one identity. The
    /// plan skips such an offer, so only the chain gives this, when the key became an active
    /// key between the plan and the block.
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

/// An offer to the acting key the plan skips: one the chain would refuse, or a transfer offer
/// that `x identity transfer accept` accepts (X-46).
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = IdentityKeyAcceptSkipped)]
pub struct Skipped {
    /// The role offered.
    pub role: Role,
    /// Why the plan skips it.
    pub reason: String,
}

/// The offers of an identity to the acting key: those it accepts and those it skips.
pub(crate) struct Offers {
    pub accepted: Vec<Accepted>,
    pub skipped: Vec<Skipped>,
}

/// The controller of `identity` now, as the module's `isController` decides an offer's issuer
/// must be (ID-51): the control key of a top-level identity, the active key of the owner of an
/// owned one.
async fn controller_of(chain: &ChainRead, identity: &ChainIdentity) -> Result<String, Failure> {
    if identity.owner_id == 0 {
        return Ok(identity.control_key.clone());
    }

    let query = QueryIdentityRequest {
        identity_id: identity.owner_id,
    };
    let owner = chain
        .query(IDENTITY, &query)
        .await?
        .identity
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no owner"))?;

    Ok(owner.active_key)
}

/// The offers the identity of a request makes to the acting key, in the order a transaction
/// accepts them: the active key first, then the control key, since accepting the control key
/// changes the controller an offer's issuer must be (ID-51). An offer this command does not
/// accept is skipped with its reason, so it never blocks the other. Two kinds are offers the
/// chain would refuse: one whose issuer no longer controls the identity, and an active offer to a
/// key that is the active key of another identity already (`key in use`). The third is a control
/// offer in the mode `WHOLE` or `IDENTITY`, which the chain would accept and
/// `x identity transfer accept` takes (X-46). `identity_not_found` without the identity and
/// `key_offer_not_found` without an offer this command accepts, listing the reasons, before
/// anything is signed.
pub(crate) async fn checked_offers(
    context: &CallContext,
    chain: &ChainRead,
    request: &Request,
) -> Result<Offers, Refused<Error>> {
    let key = context.required_acting_key()?.acting_address().to_string();

    let query = QueryIdentityByNameRequest {
        name: request.name.clone(),
    };
    let identity: ChainIdentity = match chain.query(IDENTITY_BY_NAME, &query).await {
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
    let controller = controller_of(chain, &identity).await?;

    let mut offers = Offers {
        accepted: Vec::new(),
        skipped: Vec::new(),
    };
    let roles = [
        (
            Role::Active,
            KeyRole::Active,
            &identity.pending_active_key,
            &identity.pending_active_issuer,
        ),
        (
            Role::Control,
            KeyRole::Control,
            &identity.pending_control_key,
            &identity.pending_control_issuer,
        ),
    ];
    for (name, role, offered, issuer) in roles {
        if *offered != key {
            continue;
        }
        if issuer.is_empty() || *issuer != controller {
            offers.skipped.push(Skipped {
                role: name,
                reason: format!(
                    "its issuer {issuer} no longer controls the identity, which {controller} \
                     controls now (ID-51)"
                ),
            });
            continue;
        }
        if role == KeyRole::Active
            && let Some(other) = identity_acting_as(chain, &key).await?
        {
            offers.skipped.push(Skipped {
                role: name,
                reason: format!(
                    "{key} is the active key of the identity {other} already, and a key acts \
                     for one identity (the chain refuses it: key in use)"
                ),
            });
            continue;
        }

        // ID-68: the acceptance repeats the offer's transfer mode and refund address. Only
        // ROTATE, whose offer has no price (ID-81), is a plain acceptance: the other modes sell
        // or give the organization away and are accepted with a price and conditions (X-46).
        let transfer_mode = match role {
            KeyRole::Control => identity.pending_control_mode,
            _ => TransferMode::Unspecified as i32,
        };
        if role == KeyRole::Control && transfer_mode != TransferMode::Rotate as i32 {
            offers.skipped.push(Skipped {
                role: name,
                reason: format!(
                    "a transfer offer in the mode {} is pending for it, which this command does \
                     not accept: use `x identity transfer accept {}` (X-46)",
                    TransferMode::try_from(transfer_mode)
                        .unwrap_or_default()
                        .as_str_name(),
                    request.name
                ),
            });
            continue;
        }

        offers.accepted.push(Accepted {
            role: name.name(),
            message: MsgAcceptKey {
                key: key.clone(),
                name: request.name.clone(),
                role: role as i32,
                transfer_mode,
                refund_address: match role {
                    KeyRole::Control => identity.pending_control_refund.clone(),
                    _ => String::new(),
                },
                ..Default::default()
            },
        });
    }
    if offers.accepted.is_empty() {
        let reason = match offers.skipped.as_slice() {
            [] => "no pending offer names it".to_owned(),
            skipped => skipped
                .iter()
                .map(|offer| format!("the {} offer: {}", offer.role.name(), offer.reason))
                .collect::<Vec<_>>()
                .join("; "),
        };

        return Err(Error::KeyOfferNotFound {
            name: request.name.clone(),
            key,
            reason,
        }
        .into());
    }

    Ok(offers)
}

/// The name of the identity whose active key is `key`, or `None` when it is the active key of
/// none.
async fn identity_acting_as(chain: &ChainRead, key: &str) -> Result<Option<String>, Failure> {
    let query = QueryIdentityByActiveKeyRequest {
        address: key.to_owned(),
    };

    match chain.query(IDENTITY_BY_ACTIVE_KEY, &query).await {
        Ok(found) => Ok(Some(
            found
                .identity
                .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no identity"))?
                .name,
        )),
        Err(ChainError::Refused(refusal)) if is_identity_not_found(&refusal) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// The module's refusals of an acceptance as the router's own codes, through the module's table
/// of errors; any other stays `chain_refused`.
pub(crate) fn refusal_of(error: ChainError, request: &Request, key: &str) -> Refused<Error> {
    let Some(refusal) = error.refusal().cloned() else {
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
        _ => Failure::from(error).into(),
    }
}

/// Accepts every key role the identity of a name offers the acting key and the chain would
/// accept, active and control, in one transaction it signs; it finishes a creation whose active
/// key did not accept at once. An offer the chain would refuse is skipped: one whose issuer no
/// longer controls the identity, and an active offer to a key that is the active key of another
/// identity. The command computes its plan as the plan query does and signs the fee that plan shows; with
/// the digest of the plan the person saw, a plan that changed since is `plan_changed` and
/// nothing is signed.
#[operation(
    summary = "Accept the key roles an identity offers the acting key",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &IdentityPorts,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let planned = planned(context, &ports.chain.reading(), &request).await?;
    refuse_a_changed_plan(&planned.plan, request.plan_digest.as_ref())?;
    let acting = context.required_acting_key()?;

    let submitted = ports
        .chain
        .submit(
            std::slice::from_ref(&acting.label),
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
