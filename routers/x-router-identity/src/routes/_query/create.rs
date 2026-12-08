use aura_chain_sdk::aura::identity::v1::QueryNamePriceRequest;
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use aura_chain_sdk::aura::identity::v1::MsgCreateIdentity;
use x_core::{CallContext, Coin, SafeInteger};
use x_ports::chain::{ChainRead, Estimate, TxMessage};

use crate::identity::coin_of;
use crate::ports::IdentityPortsRead;
use crate::queries::NAME_PRICE;
/// The plan shares the request and the errors of its command.
pub use crate::routes::_command::create::{Error, Request};
use crate::routes::_command::create::{message_of, refusal_of, refuse_what_is_taken};

/// What creating the identity does and costs.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = IdentityCreatePlan)]
pub struct Response {
    /// Creating an identity pays and locks coins, so it asks the person first.
    pub plan: PlanWithConsent,
    pub name: String,
    /// The control key, the acting key's address.
    pub control_key: String,
    pub active_key: String,
    /// What the name costs; the chain keeps it.
    pub name_price: Coin,
    /// What the identity locks while it exists.
    pub deposit: Coin,
    /// The gas the transaction asks for.
    pub gas: SafeInteger,
    pub fee: Coin,
}

/// The plan of a request and what its command signs: the message and the gas and fee the plan
/// shows.
pub(crate) struct Planned {
    pub plan: Response,
    pub message: MsgCreateIdentity,
    pub estimate: Estimate,
}

/// The plan of a request, the one function of the plan query and of its command.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let message = message_of(context, request)?;
    refuse_what_is_taken(context, chain, &message).await?;

    let price_query = QueryNamePriceRequest {
        name: request.name.clone(),
    };
    let price = chain
        .query(context, NAME_PRICE, &price_query)
        .await
        .map_err(|error| refusal_of(error, &message))?;
    let name_price = coin_of(price.price)?;
    let deposit = coin_of(price.deposit)?;

    let estimate = chain
        .estimate(context, &[TxMessage::of(&message)])
        .await
        .map_err(|error| refusal_of(error, &message))?;
    let gas = SafeInteger::try_from(estimate.gas_wanted)?;

    let mut steps = vec![format!(
        "create the identity `{}` controlled by {}",
        message.name, message.control_key
    )];
    if message.active_key == message.control_key {
        steps.push(format!("make {} its active key at once", message.active_key));
    } else {
        steps.push(format!(
            "offer {} the active key; it acts once its owner accepts",
            message.active_key
        ));
    }
    steps.push(format!(
        "pay {} {} for the name and lock a deposit of {} {}",
        name_price.amount, name_price.denom, deposit.amount, deposit.denom
    ));
    steps.push(format!(
        "pay a fee of {} {} for {} gas",
        estimate.fee.amount, estimate.fee.denom, estimate.gas_wanted
    ));

    let plan = Response {
        plan: PlanWithConsent::new(steps),
        name: message.name.clone(),
        control_key: message.control_key.clone(),
        active_key: message.active_key.clone(),
        name_price,
        deposit,
        gas,
        fee: estimate.fee.clone(),
    };

    Ok(Planned {
        plan,
        message,
        estimate,
    })
}

/// The plan of `identity create`: the name is free, its price and deposit, and the fee of a
/// simulated transaction, which the command signs.
#[operation(summary = "Plan the creation of an identity", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &IdentityPortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &request).await?.plan)
}
