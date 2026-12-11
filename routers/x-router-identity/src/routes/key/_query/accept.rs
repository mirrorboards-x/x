use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{CallContext, Coin, SafeInteger};
use x_ports::chain::{ChainRead, Estimate, TxMessage};

use crate::ports::IdentityPortsRead;
/// The plan shares the request and the errors of its command.
pub use crate::routes::key::_command::accept::{Error, Request};
use crate::routes::key::_command::accept::{Skipped, checked_offers, refusal_of};

/// What accepting the offers does and costs.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = IdentityKeyAcceptPlan)]
pub struct Response {
    /// Accepting a key role gives the acting key power over the identity, so it asks the
    /// person first.
    pub plan: PlanWithConsent,
    pub name: String,
    /// The acting key's address, to which the identity offered the roles.
    pub key: String,
    /// The roles the acting key accepts, `active` and `control`, in the order it accepts them.
    pub roles: Vec<String>,
    /// The offers to the acting key the chain would refuse, which the transaction leaves out.
    pub skipped: Vec<Skipped>,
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

/// The plan of a request, the one function of the plan query and of its command.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let acting = context.required_acting_key()?;
    let key = acting.acting_address().to_string();
    let offers = checked_offers(context, chain, request).await?;
    let messages: Vec<TxMessage> = offers
        .accepted
        .iter()
        .map(|offer| TxMessage::of(&offer.message))
        .collect();

    let estimate = chain
        .estimate(std::slice::from_ref(&acting.label), &messages)
        .await
        .map_err(|error| refusal_of(error, request, &key))?;
    let gas = SafeInteger::try_from(estimate.gas_wanted())?;

    let roles: Vec<String> = offers
        .accepted
        .iter()
        .map(|offer| offer.role.to_owned())
        .collect();
    let mut steps: Vec<String> = roles
        .iter()
        .map(|role| format!("make {key} the {role} key of `{}`", request.name))
        .collect();
    steps.extend(offers.skipped.iter().map(|offer| {
        format!(
            "skip the {} offer of `{}`: {}",
            offer.role.name(),
            request.name,
            offer.reason
        )
    }));
    steps.push(format!(
        "pay a fee of {} {} for {} gas, signed by `{}`",
        estimate.fee().amount,
        estimate.fee().denom,
        estimate.gas_wanted(),
        acting.label
    ));

    let plan = Response {
        plan: PlanWithConsent::new(steps),
        name: request.name.clone(),
        key,
        roles,
        skipped: offers.skipped,
        gas,
        fee: estimate.fee().clone(),
    };

    Ok(Planned {
        plan,
        messages,
        estimate,
    })
}

/// The plan of `identity key accept`: the offers the identity makes to the acting key that the
/// chain would accept, those it skips with the reason, and the fee of a simulated transaction,
/// which the command signs.
#[operation(
    summary = "Plan the acceptance of the key roles an identity offers",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &IdentityPortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &request).await?.plan)
}
