use aura_chain_sdk::aura::service::v1::{MsgCreateService, QueryParamsRequest};
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, CallContext, Coin, Failure, SafeInteger};
use x_ports::chain::bank::spendable_balance;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::subject::organization_of;
use x_ports::chain::{ChainRead, ChainRefusal, Estimate, TxMessage};

use crate::ports::ServicePortsRead;
use crate::queries::PARAMS;
use crate::routes::_command::create::{Checked, checked_message, refusal_of};
/// The plan shares the request and the errors of its command.
pub use crate::routes::_command::create::{Error, Request};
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
    /// What the service locks while it exists; the chain takes it from the hosting account of the
    /// identity's organization, not from the signer, and returns it there on deletion (SV-9).
    pub deposit: Coin,
    /// The hosting account of the identity's organization, `aura1…`, which pays the deposit.
    pub hosting_account: String,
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
    let Checked {
        message,
        hosting_account,
    } = checked_message(context, chain, request).await?;

    let params = chain
        .query(PARAMS, &QueryParamsRequest {})
        .await
        .map_err(Failure::from)?
        .params
        .ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure("the chain answered no service parameters")
        })?;
    let deposit = coin_of(params.service_deposit)?;

    // The simulation comes first, so every refusal of the grants and of the module comes in the
    // keeper's order; the hosting account is asked only when it failed for lack of funds.
    let estimate = match chain
        .estimate(
            std::slice::from_ref(&context.required_acting_key()?.label),
            &[TxMessage::of(&message)],
        )
        .await
    {
        Ok(estimate) => estimate,
        Err(error) => {
            if error
                .refusal()
                .is_some_and(ChainRefusal::is_insufficient_funds)
            {
                refuse_a_hosting_account_that_cannot_pay(
                    chain,
                    request,
                    &hosting_account,
                    &deposit,
                )
                .await?;
            }

            return Err(refusal_of(error, request, &message));
        }
    };
    let gas = SafeInteger::try_from(estimate.gas_wanted())?;

    let steps = vec![
        format!(
            "create the public service `{}` of the kind {} with the capabilities hash {}",
            request.address, message.kind, request.capabilities_hash
        ),
        format!(
            "sign with {}, the active key of the identity",
            message.signer
        ),
        format!(
            "lock a deposit of {} {} taken from the hosting account {hosting_account} of the \
             organization, not from the signer",
            deposit.amount, deposit.denom
        ),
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
        hosting_account: hosting_account.to_string(),
        gas,
        fee: estimate.fee().clone(),
    };

    Ok(Planned {
        plan,
        message,
        estimate,
    })
}

/// `hosting_account_funds_insufficient` when the hosting account spends less than the deposit of
/// the service in its denomination, which the simulation's `insufficient funds` does not say: it
/// may as well be the signer's fee. A balance that suffices leaves the refusal to the caller.
async fn refuse_a_hosting_account_that_cannot_pay(
    chain: &ChainRead,
    request: &Request,
    hosting_account: &Address,
    deposit: &Coin,
) -> Result<(), Refused<Error>> {
    let needed = deposit
        .amount
        .as_str()
        .parse::<u128>()
        .map_err(|_| NODE_ANSWER_UNREADABLE.failure("the service deposit is no amount"))?;
    // A deposit with no denomination is no coin to read a balance of: the original refusal stands.
    if deposit.denom.is_empty() {
        return Ok(());
    }
    let spendable = spendable_balance(chain, hosting_account, &deposit.denom).await?;
    if spendable < needed {
        let organization = organization_of(
            request
                .address
                .split_once(':')
                .map_or(request.address.as_str(), |(identity, _)| identity),
        );

        return Err(Error::HostingAccountFundsInsufficient {
            organization: organization.to_owned(),
            hosting_account: hosting_account.to_string(),
            deposit: format!("{needed} {}", deposit.denom),
            balance: format!("{spendable} {}", deposit.denom),
        }
        .into());
    }

    Ok(())
}

/// The plan of `service create`: the identity's active key is the acting key, the address is
/// free, the deposit and the hosting account of the organization it comes from, and the fee of a
/// simulated transaction, which the command signs. A simulation that fails for lack of funds is
/// `hosting_account_funds_insufficient` when that account spends less than the deposit.
#[operation(summary = "Plan the creation of a service", identity = "required")]
pub async fn handler(
    context: &CallContext,
    ports: &ServicePortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &request).await?.plan)
}
