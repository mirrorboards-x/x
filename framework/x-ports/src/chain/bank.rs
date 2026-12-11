//! The bank module of the SDK where more than one router of `x` reads it: what an account may
//! spend of one denomination, which the router `identity` checks of the controller that pays a key
//! replacement and the router `service` of the hosting account that pays a deposit (SV-9). It is
//! declared here once, in the lowest layer that needs it, and the substitute node answers it.

use aura_chain_sdk::cosmos::bank::v1beta1::{
    QuerySpendableBalanceByDenomRequest, QuerySpendableBalanceByDenomResponse,
};
use x_core::{Address, Failure};

use super::failures::NODE_ANSWER_UNREADABLE;
use super::{ChainRead, QueryMethod};

/// What an account may spend of one denomination: its balance less what vesting still locks.
pub const SPENDABLE_BALANCE: QueryMethod<
    QuerySpendableBalanceByDenomRequest,
    QuerySpendableBalanceByDenomResponse,
> = QueryMethod::new("/cosmos.bank.v1beta1.Query/SpendableBalanceByDenom");

/// What `address` may spend of `denom`, 0 for an account the chain does not have. A balance that
/// is no amount is `node_answer_unreadable`.
pub async fn spendable_balance(
    chain: &ChainRead,
    address: &Address,
    denom: &str,
) -> Result<u128, Failure> {
    let query = QuerySpendableBalanceByDenomRequest {
        address: address.to_string(),
        denom: denom.to_owned(),
    };

    chain
        .query(SPENDABLE_BALANCE, &query)
        .await
        .map_err(Failure::from)?
        .balance
        .map_or(Ok(0), |coin| coin.amount.parse::<u128>())
        .map_err(|_| NODE_ANSWER_UNREADABLE.failure("the spendable balance is no amount"))
}
