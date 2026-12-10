use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{CallContext, Coin, Failure, GrantExpiration, SafeInteger};
use x_ports::chain::grants::{
    allowance_for_exec, coins_text, expiration_of, generic_grant, limit_text, term_text,
};
use x_ports::chain::{ChainRead, Estimate, TxMessage};
use x_ports::clock::Clock;
use x_ports::signer::SignerRead;

use crate::grant::{
    Allowance, address_of, expiration_from, identity_acting_as, queued_expiration, spend_limit_of,
};
use crate::ports::GrantPortsRead;
/// The plan shares the request and the errors of its command.
pub use crate::routes::_command::create::{Error, Request};

/// What granting does and costs.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = GrantCreatePlan)]
pub struct Response {
    /// A grant lets another key act for the identity, so it asks the person first.
    pub plan: PlanWithConsent,
    /// The acting key, the identity's active key, which grants, `aura1…`.
    pub granter: String,
    /// The delegated key, `aura1…`.
    pub grantee: String,
    /// The identity whose active key grants, from the delegated key's scope.
    pub identity: String,
    /// The types of messages granted, from the delegated key's scope.
    pub messages: Vec<String>,
    /// Until when the grants hold.
    pub expiration: GrantExpiration,
    /// What the allowance pays at most, as the chain writes coins.
    pub spend_limit: String,
    /// The allowance the pair holds already, which the transaction revokes first; `null` when it
    /// holds none.
    pub revoked_allowance: Option<Allowance>,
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

/// The plan of a request, the one function of the plan query and of its command: the acting key
/// is the current active key of an identity, the signer lists a delegated key of that identity
/// at the grantee's address, whose scope gives the types, the spend limit and the term check,
/// and an allowance of the pair whose expiration the chain still queues is refused.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    clock: &dyn Clock,
    signer: &dyn SignerRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let network = chain.network()?;
    let acting = context.required_acting_key()?;
    let granter = acting.address();
    let grantee =
        address_of(&request.grantee, "grantee").map_err(|reason| Error::AddressInvalid { reason })?;
    let spend_limit = spend_limit_of(&request.spend_limit, &network.fee_denom)
        .map_err(|reason| Error::SpendLimitInvalid { reason })?;
    let expiration = expiration_from(request.expires.as_deref(), clock.now())
        .map_err(|reason| Error::ExpiresInvalid { reason })?;

    if acting.delegated.is_some() {
        return Err(Error::ActingKeyDelegated {
            label: acting.label.to_string(),
        }
        .into());
    }
    let identity = match identity_acting_as(chain, &granter).await? {
        Some(identity) => identity,
        None => {
            return Err(Error::NotActiveKey {
                reason: format!(
                    "the acting key `{}` ({granter}) is the active key of no identity: only an \
                     identity's active key grants for its delegated keys",
                    acting.label
                ),
            }
            .into());
        }
    };
    let keys = signer.keys().await?;
    let delegated = keys.iter().find_map(|key| {
        key.delegation
            .as_ref()
            .filter(|delegation| {
                key.public_key.address() == grantee && delegation.identity == identity
            })
            .map(|delegation| (key, delegation))
    });
    let Some((grantee_key, delegation)) = delegated else {
        return Err(Error::GranteeNotDelegated {
            reason: format!(
                "the signer lists no delegated key of {identity} at {grantee}: only a delegated \
                 key's scope says what to grant it, and `x key list` lists the keys"
            ),
        }
        .into());
    };
    let messages_granted = delegation.messages.clone();
    if messages_granted.is_empty() {
        return Err(Error::GranteeNotDelegated {
            reason: format!(
                "the scope of the delegated key `{}` holds no type of message to grant",
                grantee_key.label
            ),
        }
        .into());
    }

    let existing = chain
        .allowance_of_pair(&granter, &grantee)
        .await
        .map_err(Failure::from)?;
    if let Some(existing) = &existing {
        if !existing.readable {
            return Err(Error::AllowanceUnreadable {
                granter: granter.to_string(),
                grantee: grantee.to_string(),
                allowance: existing.allowance.type_url.clone(),
            }
            .into());
        }
        if let Some(queued) = queued_expiration(existing) {
            return Err(Error::AllowanceExpiryPending {
                granter: granter.to_string(),
                grantee: grantee.to_string(),
                expiration: queued.to_string(),
            }
            .into());
        }
    }

    let label = &grantee_key.label;
    let mut messages = Vec::new();
    let mut steps = Vec::new();
    if let Some(existing) = &existing {
        messages.push(TxMessage::of(&existing.revoked()));
        steps.push(format!(
            "revoke the fee allowance {granter} gives {grantee} now, which may still pay {}",
            limit_text(&existing.spend_limit).unwrap_or_else(|| "without a limit".to_owned())
        ));
    }
    for message in &messages_granted {
        messages.push(TxMessage::of(&generic_grant(
            &granter, &grantee, message, expiration,
        )));
        steps.push(format!(
            "let `{label}` ({grantee}) send {message} as {identity}'s active key {granter}, {}",
            term_text(expiration)
        ));
    }
    messages.push(TxMessage::of(&allowance_for_exec(
        &granter,
        &grantee,
        spend_limit.clone(),
    )));
    let spend_limit = coins_text(&spend_limit);
    steps.push(format!(
        "pay up to {spend_limit} of the fees of `{label}`'s MsgExec, without a term: the grants \
         above carry the delegation's. x cannot read the chain's queue of fee allowance \
         expirations: if an allowance of this pair with an expiration was revoked before, the \
         chain may still delete this allowance when an end-of-block cleanup takes that \
         expiration"
    ));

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
        identity,
        messages: messages_granted,
        expiration: expiration_of(expiration),
        spend_limit,
        revoked_allowance: existing.as_ref().map(Allowance::of),
        gas: SafeInteger::try_from(estimate.gas_wanted())?,
        fee: estimate.fee().clone(),
    };

    Ok(Planned {
        plan,
        messages,
        estimate,
    })
}

/// The plan of `grant create`: the types of the delegated key's scope, until when, the
/// allowance's limit without a term, an existing allowance revoked first, and the fee of a
/// simulated transaction, which the command signs.
#[operation(summary = "Plan the grants of a delegated key", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &GrantPortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &*ports.clock, &*ports.signer, &request)
        .await?
        .plan)
}
