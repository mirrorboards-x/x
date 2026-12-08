use aura_chain_sdk::aura::identity::v1::{MsgAcceptKey, MsgCreateIdentity, QueryNamePriceRequest};
use aura_chain_sdk::cosmos::bank::v1beta1::MsgSend;
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{CallContext, Coin, DecimalString, SafeInteger};
use x_ports::chain::failures::FEE_NOT_COMPUTABLE;
use x_ports::chain::{ChainRead, Estimate, TxMessage};
use x_ports::signer::{KeyInfo, SignerRead};

use crate::identity::coin_of;
use crate::ports::IdentityPortsRead;
use crate::queries::NAME_PRICE;
/// The plan shares the request and the errors of its command.
pub use crate::routes::_command::create::{Error, Request};
use crate::routes::_command::create::{
    ACCEPTANCE_GAS_LIMIT, acceptance_of, active_key_funds_of, message_of, other_active_key,
    refusal_of, refuse_what_is_taken,
};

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
    /// The gas the first transaction, the acting key's, asks for.
    pub gas: SafeInteger,
    pub fee: Coin,
    /// The second transaction, in which another active key accepts its offer; `null` when the
    /// acting key is the active key.
    pub acceptance: Option<Acceptance>,
}

/// The second transaction of a creation: another active key accepts its offer, signed by
/// itself, once the first is in a block.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = IdentityCreateAcceptance)]
pub struct Acceptance {
    /// The label of the active key, which signs it.
    pub label: String,
    /// What the first transaction sends the active key: the fee below and the funds asked for.
    /// It creates the key's account when it has none.
    pub sent: Coin,
    /// The gas it asks for: a fixed limit, since nothing can simulate it before the first
    /// transaction is in a block.
    pub gas: SafeInteger,
    pub fee: Coin,
}

/// The second transaction a command signs: the key, its message, and the gas and fee the plan
/// shows.
pub(crate) struct PlannedAcceptance {
    pub key: KeyInfo,
    pub message: MsgAcceptKey,
    pub estimate: Estimate,
}

/// The plan of a request and what its command signs: the messages of the first transaction and
/// the gas and fee the plan shows, and the second transaction when there is one.
pub(crate) struct Planned {
    pub plan: Response,
    pub message: MsgCreateIdentity,
    pub messages: Vec<TxMessage>,
    pub estimate: Estimate,
    pub acceptance: Option<PlannedAcceptance>,
}

/// The plan of a request, the one function of the plan query and of its command.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    signer: &dyn SignerRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let network = context.required_network()?;
    let acting = context.required_actor()?;
    let other_key = other_active_key(context, signer, request).await?;
    let funds = active_key_funds_of(request, other_key.as_ref())?;
    let message = message_of(context, request, other_key.as_ref())?;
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

    // The second transaction's fee is the fixed limit's; the first sends it to the active key.
    let mut messages = vec![TxMessage::of(&message)];
    let acceptance = match other_key {
        Some(key) => {
            let estimate = Estimate::of_gas(network, ACCEPTANCE_GAS_LIMIT)?;
            let not_computable = |problem: &str| FEE_NOT_COMPUTABLE.failure(problem);
            let fee: u128 = estimate.fee.amount.as_str().parse().map_err(|_| {
                not_computable("the fee of the acceptance is no whole amount")
            })?;
            let sent = fee.checked_add(funds).ok_or_else(|| {
                not_computable("the fee of the acceptance and the funds are too large")
            })?;
            messages.push(TxMessage::of(&MsgSend {
                from_address: message.control_key.clone(),
                to_address: message.active_key.clone(),
                amount: vec![ChainCoin {
                    denom: network.fee_denom.clone(),
                    amount: sent.to_string(),
                }],
            }));

            Some((key, estimate, sent))
        }
        None => None,
    };

    let estimate = chain
        .estimate(context, &acting.public_key, &messages)
        .await
        .map_err(|error| refusal_of(error, &message))?;
    let gas = SafeInteger::try_from(estimate.gas_wanted)?;

    let mut steps = vec![format!(
        "create the identity `{}` controlled by {}",
        message.name, message.control_key
    )];
    match &acceptance {
        None => steps.push(format!("make {} its active key at once", message.active_key)),
        Some((key, acceptance_estimate, sent)) => {
            let acceptance_fee = &acceptance_estimate.fee;
            steps.push(format!(
                "offer {} (`{}`) the active key",
                message.active_key, key.label
            ));
            steps.push(format!(
                "send {} {sent} {denom}: {} {denom} for the fee of its acceptance and {funds} \
                 {denom} of funds",
                message.active_key,
                acceptance_fee.amount,
                denom = network.fee_denom
            ));
        }
    }
    steps.push(format!(
        "pay {} {} for the name and lock a deposit of {} {}",
        name_price.amount, name_price.denom, deposit.amount, deposit.denom
    ));
    steps.push(format!(
        "pay a fee of {} {} for {} gas, signed by `{}`",
        estimate.fee.amount, estimate.fee.denom, estimate.gas_wanted, acting.label
    ));
    if let Some((key, acceptance_estimate, _)) = &acceptance {
        steps.push(format!(
            "then, in a second transaction, accept the active key and pay a fee of {} {} for {} \
             gas, signed by `{}`",
            acceptance_estimate.fee.amount,
            acceptance_estimate.fee.denom,
            acceptance_estimate.gas_wanted,
            key.label
        ));
    }

    let plan = Response {
        plan: PlanWithConsent::new(steps),
        name: message.name.clone(),
        control_key: message.control_key.clone(),
        active_key: message.active_key.clone(),
        name_price,
        deposit,
        gas,
        fee: estimate.fee.clone(),
        acceptance: match &acceptance {
            Some((key, acceptance_estimate, sent)) => Some(Acceptance {
                label: key.label.to_string(),
                sent: Coin {
                    denom: network.fee_denom.clone(),
                    amount: DecimalString::from(*sent),
                },
                gas: SafeInteger::try_from(acceptance_estimate.gas_wanted)?,
                fee: acceptance_estimate.fee.clone(),
            }),
            None => None,
        },
    };

    Ok(Planned {
        acceptance: acceptance.map(|(key, estimate, _)| PlannedAcceptance {
            key,
            message: acceptance_of(&message),
            estimate,
        }),
        plan,
        message,
        messages,
        estimate,
    })
}

/// The plan of `identity create`: the name is free, its price and deposit, the fee of the
/// simulated first transaction and, with another active key, the fee of its acceptance at a
/// fixed gas limit; the command signs both.
#[operation(summary = "Plan the creation of an identity", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &IdentityPortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, ports.signer.as_ref(), &request)
        .await?
        .plan)
}
