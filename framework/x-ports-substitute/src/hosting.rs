//! The messages a `MsgHostingExec` executes on the substitute node (aura-spec ID-74): the closed
//! list of the application, the one signer each must have, the hosting account, and the checks of
//! the application on swaps and deposits, as the keeper's `innerMsgs` makes them
//! (`aura-node-modules/identity/keeper/hosting.go`, `ErrInvalidHostingMsg`).
//!
//! The list is that of ID-74: the messages of a tenant of the deployment module, leases, the
//! escrow deposit, the swaps of `bme` and the transfer of `x/bank`, and the two `xs3` messages
//! `MsgCreateBucket` and `MsgDeclareReplica`. The application's own list today,
//! `HostingMsgTypeURLs` of `aura-node` (`app/types/hosting.go`), lacks the two `xs3` messages: they
//! join it with the `xs3` module in stage L4a. aura-chain-sdk has no constant of the list, so the
//! types are named here from the SDK's own messages.
//!
//! The substitute node executes the transfer of `x/bank` ([`execute`]), which is how the owner
//! drains the account before the deletion or the takeover of its identity (ID-35, ID-71), and
//! refuses every other message of the list: it has no deployments, leases, swaps, escrows or
//! buckets to run them on.

use aura_chain_sdk::aura::bme::v1::{MsgBurnAct, MsgBurnMint, MsgMintAct};
use aura_chain_sdk::aura::deployment::v1beta4::{
    MsgCloseDeployment, MsgCloseGroup, MsgCreateDeployment, MsgPauseGroup, MsgStartGroup,
    MsgUpdateDeployment,
};
use aura_chain_sdk::aura::escrow::id::v1::Scope;
use aura_chain_sdk::aura::escrow::v1::MsgAccountDeposit;
use aura_chain_sdk::aura::market::v1beta5::{MsgCloseLease, MsgCreateLease};
use aura_chain_sdk::aura::xs3::v1::{MsgCreateBucket, MsgDeclareReplica};
use aura_chain_sdk::cosmos::bank::v1beta1::MsgSend;
use pbjson_types::Any;
use prost::{Message, Name};
use x_core::Address;

use crate::aura::are_valid_coins;
use crate::chain_node::{
    Bank, NodeRefusal, SDK_INVALID_ADDRESS, SDK_INVALID_COINS, SDK_INVALID_REQUEST,
};

/// The one signer of the message in `any` if its type is on the list of ID-74, `None` if it is
/// not; `Err` when it does not decode.
fn signer_of(any: &Any) -> Result<Option<String>, String> {
    macro_rules! hosted {
        ($($message:ty => |$value:ident| $signer:expr),* $(,)?) => {
            $(
                if any.type_url == <$message>::type_url() {
                    let $value = <$message>::decode(any.value.as_ref())
                        .map_err(|error| format!("it is no {}: {error}", <$message>::NAME))?;

                    return Ok(Some($signer));
                }
            )*
        };
    }

    hosted! {
        MsgCreateDeployment => |message| message.id.unwrap_or_default().owner,
        MsgUpdateDeployment => |message| message.id.unwrap_or_default().owner,
        MsgCloseDeployment => |message| message.id.unwrap_or_default().owner,
        MsgCloseGroup => |message| message.id.unwrap_or_default().owner,
        MsgPauseGroup => |message| message.id.unwrap_or_default().owner,
        MsgStartGroup => |message| message.id.unwrap_or_default().owner,
        MsgCreateLease => |message| message.bid_id.unwrap_or_default().owner,
        MsgCloseLease => |message| message.id.unwrap_or_default().owner,
        MsgAccountDeposit => |message| message.signer,
        MsgBurnMint => |message| message.owner,
        MsgMintAct => |message| message.owner,
        MsgBurnAct => |message| message.owner,
        MsgSend => |message| message.from_address,
        MsgCreateBucket => |message| message.signer,
        MsgDeclareReplica => |message| message.signer,
    }

    Ok(None)
}

/// Why `any` is no message the hosting account `account` may execute: its type is off the list,
/// its only signer is another address, a swap pays another address, or a deposit goes to the
/// escrow of something that is no deployment of the hosting account (`CheckHostingMsg`). `Ok`
/// otherwise.
pub fn check(any: &Any, account: &Address) -> Result<(), String> {
    let signer = signer_of(any)?
        .ok_or_else(|| format!("{} is not on the list of the application", any.type_url))?;
    if signer != account.as_str() {
        return Err(format!(
            "the only signer is not the hosting account {account}, but {signer:?}"
        ));
    }

    let swap_destination = if any.type_url == MsgBurnMint::type_url() {
        MsgBurnMint::decode(any.value.as_ref())
            .ok()
            .map(|swap| swap.to)
    } else if any.type_url == MsgMintAct::type_url() {
        MsgMintAct::decode(any.value.as_ref())
            .ok()
            .map(|swap| swap.to)
    } else if any.type_url == MsgBurnAct::type_url() {
        MsgBurnAct::decode(any.value.as_ref())
            .ok()
            .map(|swap| swap.to)
    } else {
        None
    };
    if let Some(to) = swap_destination
        && to != account.as_str()
    {
        return Err(format!(
            "the destination of a swap is {to:?}, not the hosting account {account}"
        ));
    }

    if any.type_url == MsgAccountDeposit::type_url() {
        let id = MsgAccountDeposit::decode(any.value.as_ref())
            .ok()
            .and_then(|deposit| deposit.id)
            .unwrap_or_default();
        let owner = id.xid.split('/').next().unwrap_or_default();
        if id.scope != Scope::Deployment as i32 || owner != account.as_str() {
            return Err(format!(
                "the escrow {:?} is not of a deployment of the hosting account {account}",
                id.xid
            ));
        }
    }

    Ok(())
}

/// Executes `any`, a message `check` passed, with the hosting account `account` as its signer: a
/// `MsgSend` moves its coins from the account through the bank, `insufficient funds` when it
/// holds less, and any other message of the list is refused as `invalid request`, as the
/// `IDENTITY` acceptance the node does not simulate is, since the substitute has nothing to run
/// it on. The bank's checks of a `MsgSend` (`invalid address`, `invalid coins`) run here, in the
/// order of the messages, and the send restriction of ID-73 after them. The bank's blocked
/// addresses (a module account as the recipient) are not modelled.
pub fn execute(any: &Any, account: &Address, bank: &Bank<'_>) -> Result<(), NodeRefusal> {
    if any.type_url != MsgSend::type_url() {
        return Err(SDK_INVALID_REQUEST.wrap(format!(
            "the substitute node does not simulate {} inside a MsgHostingExec: it models the \
             MsgSend of x/bank only",
            any.type_url
        )));
    }

    // The bank's handler checks the message as it runs it: `MsgSend` has no `ValidateBasic` and
    // the application's `CheckHostingMsg` takes it.
    let send = MsgSend::decode(any.value.as_ref()).expect("the message was checked");
    Address::parse(&send.to_address)
        .map_err(|reason| SDK_INVALID_ADDRESS.wrap(format!("invalid to address: {reason}")))?;
    if send.amount.is_empty() || !are_valid_coins(&send.amount) {
        return Err(SDK_INVALID_COINS.wrap(format!(
            "{:?}: one or more coins, sorted by denomination without repeats, each positive",
            send.amount
        )));
    }
    // The bank's send restriction runs before any balance is touched, on all the coins (ID-73).
    let denoms: Vec<&str> = send.amount.iter().map(|coin| coin.denom.as_str()).collect();
    bank.check_send(account.as_str(), &send.to_address, &denoms)?;
    for coin in &send.amount {
        let amount = coin
            .amount
            .parse::<u128>()
            .expect("the message was checked");
        bank.send(account, &send.to_address, &coin.denom, amount)?;
    }

    Ok(())
}
