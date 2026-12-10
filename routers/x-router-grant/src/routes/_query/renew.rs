use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, CallContext, Coin, Failure, SafeInteger};
use x_ports::chain::grants::{coins_text, limit_text, term_text};
use x_ports::chain::{ChainRead, Estimate, TxMessage};
use x_ports::clock::Clock;

use crate::grant::{
    Allowance, Grant, address_of, expiration_from, queued_expiration,
    spend_limit_of,
};
use crate::ports::GrantPortsRead;
/// The plan shares the request and the errors of its command.
pub use crate::routes::_command::renew::{Error, Request};

/// What renewing does and costs.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = GrantRenewPlan)]
pub struct Response {
    /// A grant lets another key act for the identity, so it asks the person first.
    pub plan: PlanWithConsent,
    /// The acting key, which grants again, `aura1…`.
    pub granter: String,
    /// The grants as they will be: the same types to the same delegated keys, with the new term.
    pub grants: Vec<Grant>,
    /// The allowances as they will be: each delegated key's, with the new limit and no term.
    pub allowances: Vec<Allowance>,
    /// The acting key's other grants, which x does not give delegated keys and leaves as they
    /// are.
    pub untouched_grants: Vec<Grant>,
    /// The acting key's other allowances, left as they are.
    pub untouched_allowances: Vec<Allowance>,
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

/// The plan of a request, the one function of the plan query and of its command. It renews the
/// delegations x gives (`DelegationGrants`): each delegated key that holds from the acting key a
/// fee allowance for `MsgExec` alone, every one or the one `--grantee` names, its
/// `GenericAuthorization` grants granted again with the new term and its allowance revoked and
/// granted again with the new limit and no term. Every other grant and allowance stays as it
/// is, and the plan lists it. An allowance whose expiration the chain still queues is refused.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    clock: &dyn Clock,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let network = chain.network()?;
    let acting = context.required_acting_key()?;
    if acting.delegated.is_some() {
        return Err(Error::NotActiveKey {
            reason: format!(
                "`{}` is a delegated key, which grants nothing; renew with the active key it \
                 acts for",
                acting.label
            ),
        }
        .into());
    }
    let granter = acting.address();
    let only: Option<Address> = request
        .grantee
        .as_deref()
        .map(|text| address_of(text, "grantee"))
        .transpose()
        .map_err(|reason| Error::AddressInvalid { reason })?;
    let spend_limit = spend_limit_of(&request.spend_limit, &network.fee_denom)
        .map_err(|reason| Error::SpendLimitInvalid { reason })?;
    let expiration = expiration_from(request.expires.as_deref(), clock.now())
        .map_err(|reason| Error::ExpiresInvalid { reason })?;

    let mut delegations = chain
        .delegation_grants_of(&granter)
        .await
        .map_err(Failure::from)?;
    let (pairs, other_pairs): (Vec<_>, Vec<_>) = delegations
        .pairs
        .drain(..)
        .partition(|pair| only.as_ref().is_none_or(|only| pair.grantee == *only));
    for pair in other_pairs {
        delegations.untouched_grants.extend(pair.grants);
        delegations.untouched_allowances.push(pair.allowance);
    }
    if pairs.is_empty() {
        let whom = only.map_or_else(String::new, |only| format!(" to {only}"));

        return Err(Error::GrantNotFound {
            reason: format!(
                "the chain shows no delegation of {granter}{whom} to renew, a fee allowance for \
                 MsgExec alone; `x grant create` grants a delegated key anew"
            ),
        }
        .into());
    }
    let last_block = chain.last_block_time().await?;

    let limit = coins_text(&spend_limit);
    let mut messages = Vec::new();
    let mut steps = Vec::new();
    let mut grants = Vec::new();
    let mut allowances = Vec::new();
    for pair in &pairs {
        let grantee = &pair.grantee;
        if let Some(queued) = queued_expiration(&pair.allowance, last_block) {
            return Err(Error::AllowanceExpiryPending {
                granter: granter.to_string(),
                grantee: grantee.to_string(),
                expiration: queued.to_string(),
            }
            .into());
        }
        for grant in &pair.grants {
            messages.push(TxMessage::of(&grant.granted_by(&granter, expiration)));
            grants.push(Grant::of(grant, expiration));
            steps.push(format!(
                "let {grantee} send {} as {granter} again, {}",
                grant.described(),
                term_text(expiration)
            ));
        }
        messages.push(TxMessage::of(&pair.allowance.revoked()));
        messages.push(TxMessage::of(
            &pair.allowance.granted_by(&granter, spend_limit.clone()),
        ));
        allowances.push(Allowance::with(&pair.allowance, &spend_limit, None));
        steps.push(format!(
            "revoke the fee allowance of {grantee}, which may still pay {}, and grant it again \
             to pay up to {limit} of its MsgExec, without a term",
            limit_text(&pair.allowance.spend_limit).unwrap_or_else(|| "without a limit".to_owned())
        ));
    }
    for grant in &delegations.untouched_grants {
        steps.push(format!(
            "leave untouched the grant of {} to {}, which is no delegation x gives",
            grant.described(),
            grant.grantee
        ));
    }
    for allowance in &delegations.untouched_allowances {
        steps.push(format!(
            "leave untouched the fee allowance of {}, which is no delegation x gives",
            allowance.grantee
        ));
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
        grants,
        allowances,
        untouched_grants: delegations
            .untouched_grants
            .iter()
            .map(Grant::as_it_is)
            .collect(),
        untouched_allowances: delegations
            .untouched_allowances
            .iter()
            .map(Allowance::of)
            .collect(),
        gas: SafeInteger::try_from(estimate.gas_wanted())?,
        fee: estimate.fee().clone(),
    };

    Ok(Planned {
        plan,
        messages,
        estimate,
    })
}

/// The plan of `grant renew`: the grants of the acting key the chain shows with their new term,
/// each grantee's allowance with its new limit and no term, and the fee of a simulated
/// transaction, which the command signs.
#[operation(summary = "Plan the renewal of the grants of the acting key", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &GrantPortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &*ports.clock, &request).await?.plan)
}
