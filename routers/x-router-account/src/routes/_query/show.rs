use aura_chain_sdk::cosmos::bank::v1beta1::{QueryAllBalancesRequest, QueryAllBalancesResponse};
use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{Address, CallContext, Coin, DecimalString, Failure};
use x_ports::chain::QueryMethod;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;

use crate::ports::AccountPortsRead;

/// The balances of an account.
pub const ALL_BALANCES: QueryMethod<QueryAllBalancesRequest, QueryAllBalancesResponse> =
    QueryMethod::new("/cosmos.bank.v1beta1.Query/AllBalances");

/// `account show <ADDRESS>`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = AccountShowRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The account's address, `aura1…`.
    #[word]
    pub address: String,
}

/// An account of the chain.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = AccountShowResponse)]
pub struct Response {
    /// The account's address, `aura1…`.
    pub address: String,
    /// The account's type: `base`, `module` (a module's, which no key signs for),
    /// `continuous_vesting`, `delayed_vesting`, `periodic_vesting` or `permanent_locked`.
    #[serde(rename = "type")]
    pub account_type: String,
    /// The account's number, which its signatures name.
    pub account_number: DecimalString,
    /// The number of transactions the account signed so far.
    pub sequence: DecimalString,
    /// What the account holds, one coin per denomination.
    pub balances: Vec<Coin>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The address is no account address of Aura.
    #[refusal(bad_request, code = "address_invalid", message = "{reason}")]
    AddressInvalid { reason: String },

    /// The chain has no account of this address: it never received anything.
    #[refusal(
        not_found,
        code = "account_not_found",
        message = "the chain has no account {address}"
    )]
    AccountNotFound { address: String },
}

/// The account's type, number and sequence from the auth module, of any type it stores, and its
/// balances from the bank, every page of them.
#[operation(
    summary = "Show an account: its type, number, sequence and balances",
    identity = "none",
    presentation(list = "balances", name = "denom")
)]
pub async fn handler(
    _context: &CallContext,
    ports: &AccountPortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let address =
        Address::parse(&request.address).map_err(|reason| Error::AddressInvalid { reason })?;

    let Some(account) = ports.chain.account(&address).await? else {
        return Err(Error::AccountNotFound {
            address: address.to_string(),
        }
        .into());
    };

    let balances = ports
        .chain
        .query_every_page(
            ALL_BALANCES,
            |pagination| QueryAllBalancesRequest {
                address: address.to_string(),
                pagination: Some(pagination),
                ..Default::default()
            },
            |response| (response.balances, response.pagination),
        )
        .await
        .map_err(Failure::from)?
        .into_iter()
        .map(|coin| {
            let amount = DecimalString::parse(&coin.amount)
                .map_err(|problem| NODE_ANSWER_UNREADABLE.failure(problem))?;

            Ok(Coin {
                denom: coin.denom,
                amount,
            })
        })
        .collect::<Result<Vec<_>, Failure>>()?;

    Ok(Response {
        address: address.to_string(),
        account_type: account.account_type.name().to_owned(),
        account_number: DecimalString::from(account.account_number),
        sequence: DecimalString::from(account.sequence),
        balances,
    })
}
