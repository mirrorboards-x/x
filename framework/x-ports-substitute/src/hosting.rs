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
//! The substitute node executes none of these messages: it has no hosting account balances and
//! no deployments. They come with the next step of `x` (SV-9).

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
