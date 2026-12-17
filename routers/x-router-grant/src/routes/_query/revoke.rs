use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{CallContext, Coin, Failure, SafeInteger};
use x_ports::chain::grants::{
    TRANCHE_KEY_TYPES, is_tranche_key, limit_text, tranche_key_revocation,
};
use x_ports::chain::{ChainRead, Estimate, TxMessage};

use crate::grant::{Allowance, Grant, address_of, queued_expiration};
use crate::ports::GrantPortsRead;
/// The plan shares the request and the errors of its command.
pub use crate::routes::_command::revoke::{Error, Request};

/// What revoking does and costs.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = GrantRevokePlan)]
pub struct Response {
    /// Revoking ends what another key may do for the identity, so it asks the person first.
    pub plan: PlanWithConsent,
    /// The acting key, which revokes, `aura1…`.
    pub granter: String,
    pub grantee: String,
    /// The grants it revokes.
    pub grants: Vec<Grant>,
    /// The grants of the pair x cannot revoke: their authorization's type of messages is none x
    /// derives from `aura-chain-sdk`, and `MsgRevoke` names a type of messages. They stay.
    pub not_revocable: Vec<Grant>,
    /// The fee allowance it revokes; `null` when the pair holds none.
    pub allowance: Option<Allowance>,
    /// The gas the transaction asks for.
    pub gas: SafeInteger,
    pub fee: Coin,
}

/// The plan of a request and what its command signs: the messages and the gas and fee the plan
/// shows.
pub(crate) struct Planned {
    pub plan: Response,
    pub messages: Vec<TxMessage>,
    pub estimate: Estimate,
}

/// The plan of a request, the one function of the plan query and of its command: every grant
/// of the acting key to the grantee the chain shows whose type of messages x derives, by that
/// type, and its allowance, or `grant_not_found` when the pair holds neither; a grant of another
/// authorization stays, listed. An allowance whose expiration the chain still queues is revoked,
/// and the plan says that an allowance granted to the pair again before then ends then.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let acting = context.required_acting_key()?;
    if acting.delegated.is_some() {
        return Err(Error::ActingKeyDelegated {
            label: acting.label.to_string(),
        }
        .into());
    }
    let granter = acting.address();
    let grantee = address_of(&request.grantee, "grantee")
        .map_err(|reason| Error::AddressInvalid { reason })?;

    let (mut grants, not_revocable): (Vec<_>, Vec<_>) = chain
        .grants_of_granter(&granter)
        .await
        .map_err(Failure::from)?
        .into_iter()
        .filter(|grant| grant.grantee == grantee)
        .partition(|grant| grant.message.is_some());
    let allowance = chain
        .allowances_of_granter(&granter)
        .await
        .map_err(Failure::from)?
        .into_iter()
        .find(|allowance| allowance.grantee == grantee);
    if grants.is_empty() && allowance.is_none() {
        let left = if not_revocable.is_empty() {
            String::new()
        } else {
            format!(
                ", only {} grants of authorizations x cannot revoke",
                not_revocable.len()
            )
        };

        return Err(Error::GrantNotFound {
            reason: format!(
                "the chain shows no grant and no fee allowance of {granter} to {grantee} that x \
                 revokes{left}; nothing to revoke"
            ),
        }
        .into());
    }

    let mut messages = Vec::new();
    let mut steps = Vec::new();
    // A tranche-key, whose grants are exactly its two types and which holds an allowance, is
    // revoked by the one consent of three messages the vault takes (xvault-spec XV-60): a lone
    // revocation, or one without the allowance's, it refuses. `grant revoke` takes a grantee, not
    // a type, so no narrower revocation exists; a pair that holds one of the two types, or no
    // allowance, is no tranche-key here and is revoked as it is.
    let held: Vec<String> = grants
        .iter()
        .filter_map(|grant| grant.message.clone())
        .collect();
    let tranche_key = allowance.is_some() && grants.len() == held.len() && is_tranche_key(&held);
    if tranche_key {
        grants.sort_by_key(|grant| {
            TRANCHE_KEY_TYPES
                .iter()
                .position(|message| grant.message.as_deref() == Some(*message))
        });
        messages.extend(
            tranche_key_revocation(&granter, &grantee)
                .into_iter()
                .map(TxMessage::from_any),
        );
        steps.push(format!(
            "note: {grantee} is a tranche-key (aura-spec MS-92), so its two grants and its fee \
             allowance are revoked together, in one approval of three messages: the vault takes \
             no lone revocation of one of them"
        ));
    }
    for grant in &grants {
        let revoked = grant
            .revoked()
            .expect("a revocable grant names its messages' type");
        if !tranche_key {
            messages.push(TxMessage::of(&revoked));
        }
        steps.push(format!(
            "stop letting {grantee} send {} as {granter}",
            grant.described()
        ));
    }
    for grant in &not_revocable {
        steps.push(format!(
            "leave the grant of {} to {grantee}: x cannot derive the type of messages it allows, \
             which a revocation names",
            grant.described()
        ));
    }
    if let Some(allowance) = &allowance {
        if !tranche_key {
            messages.push(TxMessage::of(&allowance.revoked()));
        }
        steps.push(format!(
            "revoke the fee allowance {granter} gives {grantee}, which may still pay {}",
            limit_text(&allowance.spend_limit).unwrap_or_else(|| "without a limit".to_owned())
        ));
        if let Some(queued) = queued_expiration(allowance) {
            steps.push(format!(
                "note: the allowance has the expiration {queued}, which the chain's feegrant \
                 module (v0.2.0) keeps queued after the revocation until an end-of-block cleanup \
                 takes it, and then it deletes the allowance the pair holds: grant {grantee} \
                 again only once that has happened"
            ));
        }
    }

    let estimate = chain
        .estimate(std::slice::from_ref(&acting.label), &messages)
        .await
        .map_err(Failure::from)?;
    steps.push(format!(
        "pay a fee of {} {} for {} gas, signed by `{}`",
        estimate.fee().amount,
        estimate.fee().denom,
        estimate.gas_wanted(),
        acting.label
    ));

    let plan = Response {
        plan: PlanWithConsent::new(steps),
        granter: granter.to_string(),
        grantee: grantee.to_string(),
        grants: grants.iter().map(Grant::as_it_is).collect(),
        not_revocable: not_revocable.iter().map(Grant::as_it_is).collect(),
        allowance: allowance.as_ref().map(Allowance::of),
        gas: SafeInteger::try_from(estimate.gas_wanted())?,
        fee: estimate.fee().clone(),
    };

    Ok(Planned {
        plan,
        messages,
        estimate,
    })
}

/// The plan of `grant revoke`: every grant of the acting key to the grantee, its allowance, and
/// the fee of a simulated transaction, which the command signs.
#[operation(
    summary = "Plan the revocation of the grants to a grantee",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &GrantPortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &request).await?.plan)
}
