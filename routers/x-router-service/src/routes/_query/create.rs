use aura_chain_sdk::aura::service::v1::{MsgCreateService, QueryParamsRequest};
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{CallContext, Coin, Failure, SafeInteger};
use x_ports::chain::{ChainRead, Estimate, TxMessage};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;

use crate::ports::ServicePortsRead;
use crate::queries::PARAMS;
/// The plan shares the request and the errors of its command.
pub use crate::routes::_command::create::{Error, Request};
use crate::routes::_command::create::{checked_message, refusal_of};
use crate::service::coin_of;

/// What creating the service does and costs.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = ServiceCreatePlan)]
pub struct Response {
    /// Creating a service locks coins, so it asks the person first.
    pub plan: PlanWithConsent,
    pub address: String,
    pub kind: String,
    pub capabilities_hash: String,
    /// The active key of the identity, the acting key, which signs.
    pub signer: String,
    /// What the service locks while it exists.
    pub deposit: Coin,
    /// The gas the transaction asks for.
    pub gas: SafeInteger,
    pub fee: Coin,
}

/// The plan of a request and what its command signs: the message and the gas and fee the plan
/// shows.
pub(crate) struct Planned {
    pub plan: Response,
    pub message: MsgCreateService,
    pub estimate: Estimate,
}

/// The plan of a request, the one function of the plan query and of its command.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let message = checked_message(context, chain, request).await?;

    let params = chain
        .query(PARAMS, &QueryParamsRequest {})
        .await
        .map_err(Failure::from)?
        .params
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no service parameters"))?;
    let deposit = coin_of(params.service_deposit)?;

    let estimate = chain
        .estimate(
            std::slice::from_ref(&context.required_acting_key()?.label),
            &[TxMessage::of(&message)],
        )
        .await
        .map_err(|error| refusal_of(error, request, &message))?;
    let gas = SafeInteger::try_from(estimate.gas_wanted())?;

    let steps = vec![
        format!(
            "create the public service `{}` of the kind {} with the capabilities hash {}",
            request.address, message.kind, request.capabilities_hash
        ),
        format!("sign with {}, the active key of the identity", message.signer),
        format!("lock a deposit of {} {}", deposit.amount, deposit.denom),
        format!(
            "pay a fee of {} {} for {} gas",
            estimate.fee().amount,
            estimate.fee().denom,
            estimate.gas_wanted()
        ),
    ];

    let plan = Response {
        plan: PlanWithConsent::new(steps),
        address: request.address.clone(),
        kind: message.kind.clone(),
        capabilities_hash: request.capabilities_hash.clone(),
        signer: message.signer.clone(),
        deposit,
        gas,
        fee: estimate.fee().clone(),
    };

    Ok(Planned {
        plan,
        message,
        estimate,
    })
}

/// The plan of `service create`: the identity's active key is the acting key, the address is
/// free, the deposit, and the fee of a simulated transaction, which the command signs.
#[operation(summary = "Plan the creation of a service", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &ServicePortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &request).await?.plan)
}
