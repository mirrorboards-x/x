use aura_chain_sdk::aura::identity::v1::{MsgAcceptKey, MsgCreateIdentity, QueryNamePriceRequest};
use aura_chain_sdk::cosmos::bank::v1beta1::MsgSend;
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{CallContext, Coin, DecimalString, NamedKey, SafeInteger};
use x_ports::chain::failures::FEE_NOT_COMPUTABLE;
use x_ports::chain::{ChainRead, Estimate, TxMessage};

use crate::identity::coin_of;
use crate::ports::IdentityPortsRead;
use crate::queries::NAME_PRICE;
/// The plan shares the request and the errors of its command.
pub use crate::routes::_command::create::{Error, Request};
use crate::routes::_command::create::{
    ACCEPTANCE_GAS_EXPECTED, acceptance_of, active_key_funds_of, message_of, other_active_key,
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
    /// The fee of the first transaction.
    pub fee: Coin,
    /// What the first transaction sends another active key: the fee of its acceptance and the
    /// funds asked for, which create its account when it has none; `null` when the acting key
    /// is the active key.
    pub sent_to_active_key: Option<Coin>,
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
    /// The gas it asks for: the gas the plan assumes it uses times the network's adjustment,
    /// since nothing can simulate it before the first transaction is in a block.
    pub gas: SafeInteger,
    pub fee: Coin,
}

/// The second transaction a command signs: the key, its message, and the gas and fee the plan
/// shows.
pub(crate) struct PlannedAcceptance {
    pub key: NamedKey,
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

/// The second transaction while the plan is computed, and what the first sends its key.
struct Second {
    key: NamedKey,
    estimate: Estimate,
    sent: Coin,
}

/// The plan of a request, the one function of the plan query and of its command.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let network = context.required_network()?;
    let acting = context.required_actor()?;
    let other_key = other_active_key(context, request)?;
    let funds = active_key_funds_of(request, other_key)?;
    let message = message_of(context, request, other_key)?;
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

    // The second transaction's gas and fee follow the gas the plan assumes it uses; the first
    // sends its fee and the funds to the active key.
    let mut messages = vec![TxMessage::of(&message)];
    let second = match other_key {
        Some(key) => {
            let estimate = Estimate::of_gas_used(network, ACCEPTANCE_GAS_EXPECTED)?;
            let fee: u128 = estimate.fee.amount.as_str().parse().map_err(|_| {
                FEE_NOT_COMPUTABLE.failure("the fee of the acceptance is no whole amount")
            })?;
            let sent = fee.checked_add(funds).ok_or_else(|| Error::ActiveKeyFundsInvalid {
                reason: format!(
                    "{funds} {denom} of funds and the fee of the acceptance, {fee} {denom}, are \
                     more than any amount",
                    denom = network.fee_denom
                ),
            })?;
            messages.push(TxMessage::of(&MsgSend {
                from_address: message.control_key.clone(),
                to_address: message.active_key.clone(),
                amount: vec![ChainCoin {
                    denom: network.fee_denom.clone(),
                    amount: sent.to_string(),
                }],
            }));

            Some(Second {
                key: key.clone(),
                estimate,
                sent: Coin {
                    denom: network.fee_denom.clone(),
                    amount: DecimalString::from(sent),
                },
            })
        }
        None => None,
    };

    let estimate = chain
        .estimate(context, &acting.label, &messages)
        .await
        .map_err(|error| refusal_of(error, &message))?;
    let gas = SafeInteger::try_from(estimate.gas_wanted)?;

    let mut steps = vec![format!(
        "create the identity `{}` controlled by {}",
        message.name, message.control_key
    )];
    match &second {
        None => steps.push(format!("make {} its active key at once", message.active_key)),
        Some(second) => {
            steps.push(format!(
                "offer {} (`{}`) the active key",
                message.active_key, second.key.label
            ));
            steps.push(format!(
                "send {} {} {denom}: {} {denom} for the fee of its acceptance and {funds} \
                 {denom} of funds",
                message.active_key,
                second.sent.amount,
                second.estimate.fee.amount,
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
    if let Some(second) = &second {
        steps.push(format!(
            "then, in a second transaction, accept the active key and pay a fee of {} {} for {} \
             gas, signed by `{}`",
            second.estimate.fee.amount,
            second.estimate.fee.denom,
            second.estimate.gas_wanted,
            second.key.label
        ));
    }

    let acceptance = match &second {
        Some(second) => Some(Acceptance {
            label: second.key.label.to_string(),
            gas: SafeInteger::try_from(second.estimate.gas_wanted)?,
            fee: second.estimate.fee.clone(),
        }),
        None => None,
    };
    let plan = Response {
        plan: PlanWithConsent::new(steps),
        name: message.name.clone(),
        control_key: message.control_key.clone(),
        active_key: message.active_key.clone(),
        name_price,
        deposit,
        gas,
        fee: estimate.fee.clone(),
        sent_to_active_key: second.as_ref().map(|second| second.sent.clone()),
        acceptance,
    };

    Ok(Planned {
        acceptance: second.map(|second| PlannedAcceptance {
            key: second.key,
            message: acceptance_of(&message),
            estimate: second.estimate,
        }),
        plan,
        message,
        messages,
        estimate,
    })
}

/// The plan of `identity create`: the name is free, its price and deposit, the fee of the
/// simulated first transaction and, with another active key, what it sends that key and the fee
/// of its acceptance at the gas the plan assumes; the command signs both.
#[operation(summary = "Plan the creation of an identity", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &IdentityPortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &request).await?.plan)
}
