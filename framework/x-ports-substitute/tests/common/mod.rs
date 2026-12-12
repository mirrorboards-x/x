//! What the scenarios of the modules mounted on the substitute node share: the example world
//! with its test keys, a transaction signed by a test key in its block, a query of the chain
//! port, and the balances of the accounts. Every test that uses it runs on the world without its
//! scripted buckets (`ExampleWorld::without_buckets`), since these tests count and name the first
//! buckets themselves.

#![allow(dead_code)]

use std::rc::Rc;

use aura_chain_sdk::aura::identity::v1::MsgHostingExec;
use aura_chain_sdk::cosmos::base::v1beta1::Coin;
use pbjson_types::Any;
use prost::{Message, Name};
use x_core::network::LOCALNET;
use x_core::{CallContext, CallContextOptions, Cancellation, KeyLabel, NamedKey, Network};
use x_ports::chain::{ChainError, ChainRefusal, QueryMethod, Submitted, TxMessage};
use x_ports::port_set::{CallBinding, CallLife, CallPorts, PortSet, SimplePorts};
use x_ports_substitute::chain_node::NodeAccount;
use x_ports_substitute::signer::substitute_public_key;
use x_ports_substitute::{ExampleWorld, SubstituteSigner};

/// The gas a transaction of a scenario is given: more than any of its messages use.
pub const GAS: u64 = 600_000;

/// The example world without its buckets and a signer of the test keys `alice` and `bob`: `alice`
/// is the active key of `acme`, identity 1, whose hosting account holds
/// [`ExampleWorld::HOSTING_FUNDS`] uakt.
pub fn world() -> (ExampleWorld, Rc<SubstituteSigner>) {
    (
        ExampleWorld::without_buckets(),
        Rc::new(SubstituteSigner::with_keys(&["alice", "bob"])),
    )
}

/// The ports of one call on the localnet whose context names the test key `key`.
pub fn ports_naming(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    key: &str,
) -> (CallPorts, CallLife) {
    let context = Rc::new(CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: vec![NamedKey {
            label: KeyLabel::parse(key).unwrap(),
            public_key: substitute_public_key(key),
            delegated: None,
        }],
        cancellation: Cancellation::new(),
    }));

    PortSet::new(SimplePorts {
        signer: signer.clone(),
        ..world.simple_ports()
    })
    .for_call(CallBinding {
        network: Network::built_in(LOCALNET),
        context,
    })
}

pub fn address(key: &str) -> String {
    substitute_public_key(key).address().to_string()
}

pub fn any_of<M: Message + Name>(message: &M) -> Any {
    Any {
        type_url: M::type_url(),
        value: message.encode_to_vec().into(),
    }
}

pub fn coin(denom: &str, amount: u128) -> Coin {
    Coin {
        denom: denom.to_owned(),
        amount: amount.to_string(),
    }
}

/// `messages` signed by the test key `key`, in a block at once, with no simulation before it, so
/// that a refusal is the chain's own: its codespace, code and log.
pub async fn send(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    key: &str,
    messages: Vec<TxMessage>,
) -> Result<Submitted, ChainError> {
    let (ports, _life) = ports_naming(world, signer, key);
    let estimate = ports.chain.reading().estimate_of_gas(GAS).unwrap();

    ports
        .chain
        .submit(&[KeyLabel::parse(key).unwrap()], messages, &estimate)
        .await
}

/// The codespace, code and log of the refusal of a transaction.
pub fn refusal(outcome: Result<Submitted, ChainError>) -> (String, u32, String) {
    let error = outcome.expect_err("the chain refused");
    let refusal = error
        .refusal()
        .unwrap_or_else(|| panic!("no refusal of the chain: {error:?}"));

    (refusal.codespace.clone(), refusal.code, refusal.log.clone())
}

/// The `MsgHostingExec` of the active key `key` of the identity `identity_id`, signed in a block.
pub async fn hosted(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    key: &str,
    identity_id: u64,
    inner: Vec<Any>,
) -> Result<Submitted, ChainError> {
    let message = TxMessage::of(&MsgHostingExec {
        signer: address(key),
        identity_id,
        msgs: inner,
    });

    send(world, signer, key, vec![message]).await
}

/// The answer of a query of the chain port, or the chain's refusal of it.
pub async fn ask<Request, Response>(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    method: QueryMethod<Request, Response>,
    request: Request,
) -> Result<Response, ChainRefusal>
where
    Request: Message,
    Response: Message + Default,
{
    let (ports, _life) = ports_naming(world, signer, "alice");

    match ports.chain.reading().query(method, &request).await {
        Ok(response) => Ok(response),
        Err(error) => Err(error
            .refusal()
            .unwrap_or_else(|| panic!("no refusal of the chain: {error:?}"))
            .clone()),
    }
}

/// What the account `address` holds of `denom`.
pub fn balance_of(world: &ExampleWorld, address: &x_core::Address, denom: &str) -> u128 {
    world
        .node
        .account(address)
        .and_then(|account| {
            account
                .balances
                .iter()
                .find(|(held, _)| held == denom)
                .map(|(_, amount)| *amount)
        })
        .unwrap_or(0)
}

/// Sets the balance of the hosting account of the identity `identity_id` to `amount` of `denom`,
/// with no other coin.
pub fn fund_hosting(world: &ExampleWorld, identity_id: u64, denom: &str, amount: u128) {
    let account = x_ports::chain::identity::hosting_account(identity_id);
    let number = world
        .node
        .account(&account)
        .map_or(900 + identity_id, |held| held.account_number);
    world.node.set_account(
        &account,
        NodeAccount::base(number, 0, vec![(denom.to_owned(), amount)]),
    );
}
