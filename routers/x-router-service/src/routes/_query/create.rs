use aura_chain_sdk::aura::service::v1::QueryParamsRequest;
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{CallContext, Coin, Failure, SafeInteger};
use x_ports::chain::TxMessage;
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

/// The plan of `service create`: the identity's active key is the acting key, the address is
/// free, the deposit, and the fee of a simulated transaction.
#[operation(summary = "Plan the creation of a service", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &ServicePortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let message = checked_message(context, &ports.chain, &request).await?;

    let params = ports
        .chain
        .query(context, PARAMS, &QueryParamsRequest {})
        .await
        .map_err(Failure::from)?
        .params
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no service parameters"))?;
    let deposit = coin_of(params.service_deposit)?;

    let estimate = ports
        .chain
        .estimate(context, &[TxMessage::of(&message)])
        .await
        .map_err(|error| refusal_of(error, &request))?;
    let gas = SafeInteger::try_from(estimate.gas_wanted)?;

    let steps = vec![
        format!(
            "create the public service `{}` of the kind {} with the capabilities hash {}",
            request.address, message.kind, request.capabilities_hash
        ),
        format!("sign with {}, the active key of the identity", message.signer),
        format!("lock a deposit of {} {}", deposit.amount, deposit.denom),
        format!(
            "pay a fee of {} {} for {} gas",
            estimate.fee.amount, estimate.fee.denom, estimate.gas_wanted
        ),
    ];

    Ok(Response {
        plan: PlanWithConsent::new(steps),
        address: request.address,
        kind: message.kind,
        capabilities_hash: request.capabilities_hash,
        signer: message.signer,
        deposit,
        gas,
        fee: estimate.fee,
    })
}
