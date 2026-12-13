//! The messages a `MsgHostingExec` executes on the substitute node (aura-spec ID-74): the closed
//! list of the application, the one signer each must have, the hosting account, and the checks of
//! the application on swaps and deposits, as the keeper's `innerMsgs` makes them
//! (`aura-node-modules/identity/keeper/hosting.go`, `ErrInvalidHostingMsg`).
//!
//! The list is that of ID-74, `HostingMsgTypeURLs` of `aura-node` (`app/types/hosting.go`): the
//! messages of a tenant of the deployment module, leases, the escrow deposit, the swaps of `bme`
//! and the transfer of `x/bank`, and the two `xs3` messages `MsgCreateBucket` and
//! `MsgDeclareReplica`. aura-chain-sdk has no constant of the list, so the types are named here
//! from the SDK's own messages.
//!
//! The substitute node executes the transfer of `x/bank` ([`execute`]), which is how the owner
//! drains the account before the deletion or the takeover of its identity (ID-35, ID-71), and
//! the messages that a module mounted on the node hosts ([`Hosted`]): `MsgCreateBucket` of
//! `xs3` and the swaps of `bme`. It refuses every other message of the list: it has no
//! deployments, leases, escrows or replicas to run them on, and so no `MsgDeclareReplica`.

use aura_chain_sdk::aura::bme::v1::{MsgBurnAct, MsgBurnMint, MsgMintAct};
use aura_chain_sdk::aura::deployment::v1beta4::{
    MsgCloseDeployment, MsgCloseGroup, MsgCreateDeployment, MsgPauseGroup, MsgStartGroup,
    MsgUpdateDeployment,
};
use aura_chain_sdk::aura::escrow::id::v1::Scope;
use aura_chain_sdk::aura::escrow::v1::MsgAccountDeposit;
use aura_chain_sdk::aura::market::v1beta5::{MsgCloseLease, MsgCreateLease};
use aura_chain_sdk::aura::xs3::v1::{MsgCreateBucket, MsgDeclareReplica};
use aura_chain_sdk::cosmos::bank::v1beta1::{MsgSend, MsgSendResponse};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use pbjson_types::Any;
use prost::{Message, Name};
use x_core::Address;

use crate::aura::are_valid_coins;
use crate::chain_node::{
    Bank, NodeRefusal, SDK_INVALID_ADDRESS, SDK_INVALID_COINS, SDK_INVALID_REQUEST, SDK_TX_DECODE,
    SubstituteNode,
};

/// The refusal of a test's request to change the response of a message that no module runs inside
/// a `MsgHostingExec`: the test names the wrong type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoModuleRuns {
    type_url: String,
}

impl std::fmt::Display for NoModuleRuns {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "no module runs {} inside a MsgHostingExec",
            self.type_url
        )
    }
}

impl std::error::Error for NoModuleRuns {}

/// A message of the hosting account that a module runs: what its handler does with the account as
/// the signer, and the response it gives, which `MsgHostingExec` carries in its results.
pub(crate) type HostedHandler = Rc<dyn Fn(&Address, &Bank<'_>, &Any) -> Result<Any, NodeRefusal>>;

/// The messages the modules mounted on the node run inside a `MsgHostingExec`, by their types:
/// the router the application's keeper runs them through (`HostingRouter`).
#[derive(Clone, Default)]
pub(crate) struct Hosted(Rc<RefCell<BTreeMap<String, HostedHandler>>>);

impl Hosted {
    /// Lets the messages of the type `type_url` run inside a `MsgHostingExec` with `handler`.
    pub(crate) fn add(&self, type_url: String, handler: HostedHandler) {
        self.0.borrow_mut().insert(type_url, handler);
    }

    /// Makes the response of the message of the type `type_url` unreadable to a decoder of its
    /// type, after the handler has run: its changes stay, as those of a message whose result a
    /// client cannot read.
    ///
    /// # Errors
    ///
    /// [`NoModuleRuns`] when no module mounted a message of that type in the router.
    pub(crate) fn garble_response(&self, type_url: &str) -> Result<(), NoModuleRuns> {
        // Field 1 as a length-delimited string: the wire type of no `uint64` field.
        self.replace_response(type_url, &[0x0a, 0x01, b'x'])
    }

    /// Makes the response of the message of the type `type_url` empty, after the handler has run:
    /// a decoder of its type reads the default of every field.
    ///
    /// # Errors
    ///
    /// [`NoModuleRuns`] when no module mounted a message of that type in the router.
    pub(crate) fn empty_response(&self, type_url: &str) -> Result<(), NoModuleRuns> {
        self.replace_response(type_url, &[])
    }

    fn replace_response(&self, type_url: &str, value: &'static [u8]) -> Result<(), NoModuleRuns> {
        let handler = self.handler_of(type_url).ok_or_else(|| NoModuleRuns {
            type_url: type_url.to_owned(),
        })?;
        self.add(
            type_url.to_owned(),
            Rc::new(move |signer: &Address, bank: &Bank<'_>, any: &Any| {
                let mut response = handler(signer, bank, any)?;
                response.value = value.to_vec().into();

                Ok(response)
            }),
        );

        Ok(())
    }

    fn handler_of(&self, type_url: &str) -> Option<HostedHandler> {
        self.0.borrow().get(type_url).cloned()
    }
}

/// Mounts the messages of the type `M` of a module on the node, and, when `hosted` names the
/// router of `MsgHostingExec`, in that router too, where the message's own `ValidateBasic` runs
/// before its handler, as the keeper's `run` does. `module` is the state the module's handler
/// reads, which both routes share.
pub(crate) fn mount_message<S, M, R>(
    node: &SubstituteNode,
    hosted: Option<&Hosted>,
    module: &S,
    signer: fn(&M) -> String,
    validate: fn(&M) -> Result<(), NodeRefusal>,
    deliver: fn(&S, &Address, &Bank<'_>, M) -> Result<R, NodeRefusal>,
) where
    S: Clone + 'static,
    M: Message + Name + Default + 'static,
    R: Message + Name + 'static,
{
    let shared = module.clone();
    node.answer_message(
        signer,
        validate,
        move |signer: &Address, bank: &Bank<'_>, message: M| {
            deliver(&shared, signer, bank, message)
        },
    );

    let Some(hosted) = hosted else {
        return;
    };
    let shared = module.clone();
    hosted.add(
        M::type_url(),
        Rc::new(move |signer: &Address, bank: &Bank<'_>, any: &Any| {
            let message = M::decode(any.value.as_ref())
                .map_err(|error| SDK_TX_DECODE.wrap(format!("it is no {}: {error}", M::NAME)))?;
            validate(&message)?;
            let response = deliver(&shared, signer, bank, message)?;

            Ok(Any {
                type_url: R::type_url(),
                value: response.encode_to_vec().into(),
            })
        }),
    );
}

/// Whether the message in `any` is a swap of the module `bme` that burns a coin that is not the
/// settlement denomination (BU-30): `MsgMintACT` burns `uakt`, which no budget governs, and
/// `MsgBurnMint` does when it burns `uakt`. `MsgBurnACT` and `MsgBurnMint` from `uact` burn ACT,
/// which the budget charges, so the chain does not revert them.
pub(crate) fn burns_unbudgeted_coin(any: &Any) -> bool {
    let burned = if any.type_url == MsgMintAct::type_url() {
        MsgMintAct::decode(any.value.as_ref())
            .ok()
            .and_then(|message| message.coins_to_burn)
    } else if any.type_url == MsgBurnMint::type_url() {
        MsgBurnMint::decode(any.value.as_ref())
            .ok()
            .and_then(|message| message.coins_to_burn)
    } else {
        None
    };

    burned.is_some_and(|coin| coin.denom != crate::aura::SETTLEMENT_DENOM)
}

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

/// Executes `any`, a message `check` passed, with the hosting account `account` as its signer, and
/// gives its response: a `MsgSend` moves its coins from the account through the bank,
/// `insufficient funds` when it holds less; a message a module hosts runs by that module's
/// handler; and any other message of the list is refused as `invalid request`, as the `IDENTITY`
/// acceptance the node does not simulate is, since the substitute has nothing to run it on. The
/// bank's checks of a `MsgSend` (`invalid address`, `invalid coins`) run here, in the order of the
/// messages, and the send restriction of ID-73 after them. The bank's blocked addresses (a module
/// account as the recipient) are not modelled.
pub(crate) fn execute(
    any: &Any,
    account: &Address,
    bank: &Bank<'_>,
    hosted: &Hosted,
) -> Result<Any, NodeRefusal> {
    if let Some(handler) = hosted.handler_of(&any.type_url) {
        return handler(account, bank, any);
    }
    if any.type_url != MsgSend::type_url() {
        return Err(SDK_INVALID_REQUEST.wrap(format!(
            "the substitute node does not simulate {} inside a MsgHostingExec: it models the \
             MsgSend of x/bank and the messages the modules mounted on it host",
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

    Ok(Any {
        type_url: MsgSendResponse::type_url(),
        value: MsgSendResponse {}.encode_to_vec().into(),
    })
}
