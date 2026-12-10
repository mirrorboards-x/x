//! The chain port on the shared `ax` localnet `aura-local-1` (x-spec, decisions X-28 and X-29),
//! through the system's network and clock: a delegated key's `MsgExec` whose fee the allowance
//! of the active key it acts for pays, and a transaction of two signers. It needs the running
//! localnet (RPC at `http://localhost:26657`, validator container
//! `ax-aura-local-1-validator-0`, whose keyring holds the funded key `tenant`), so it is ignored
//! by default:
//!
//! ```sh
//! cargo test -p x-host-terminal --test localnet -- --ignored --nocapture
//! ```
//!
//! It acts with fresh keys of random labels, funds them from `tenant` with the node's own CLI in
//! the validator container, creates an identity of a random name and stops, restarts or
//! reconfigures nothing. It prints the gas and fees it measured.

use std::process::Command;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aura_chain_sdk::aura::identity::v1::MsgCreateIdentity;
use aura_chain_sdk::cosmos::authz::v1beta1::{GenericAuthorization, Grant, MsgGrant};
use aura_chain_sdk::cosmos::bank::v1beta1::MsgSend;
use aura_chain_sdk::cosmos::base::v1beta1::Coin;
use aura_chain_sdk::cosmos::feegrant::v1beta1::{
    AllowedMsgAllowance, BasicAllowance, MsgGrantAllowance, QueryAllowanceRequest,
    QueryAllowanceResponse,
};
use x_core::network::LOCALNET;
use x_core::{
    CallContext, CallContextOptions, Cancellation, Delegation, KeyLabel, NamedKey, Network,
};
use x_ports::chain::{ChainRead, QueryMethod, Submitted, TxMessage};
use x_ports::port_set::{CallBinding, CallLife, CallPorts, PortSet, SimplePorts};
use x_ports_substitute::SubstituteSigner;
use x_ports_substitute::signer::substitute_public_key;
use x_ports_system::{SystemClock, SystemNetwork, SystemNetworkOptions};

const VALIDATOR: &str = "ax-aura-local-1-validator-0";

const SEND: &str = "/cosmos.bank.v1beta1.MsgSend";
const EXEC: &str = "/cosmos.authz.v1beta1.MsgExec";

const ALLOWANCE: QueryMethod<QueryAllowanceRequest, QueryAllowanceResponse> =
    QueryMethod::new("/cosmos.feegrant.v1beta1.Query/Allowance");

/// The spend limit of the allowance the active key gives the delegated key, in uakt.
const SPEND_LIMIT: u128 = 2_000_000;

/// A suffix no earlier run used: the time in nanoseconds and the process, in base 36.
fn suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
        ^ u128::from(std::process::id());
    let mut number = nanos % 36u128.pow(8);
    let mut text = String::new();
    for _ in 0..8 {
        let digit = (number % 36) as u32;
        text.push(char::from_digit(digit, 36).unwrap());
        number /= 36;
    }

    text
}

/// Sends `amount` uakt from the validator's `tenant` to `address` with the node's own CLI.
fn fund(address: &str, amount: u128) {
    let output = Command::new("docker")
        .args([
            "exec",
            VALIDATOR,
            "aura",
            "tx",
            "bank",
            "send",
            "tenant",
            address,
            &format!("{amount}uakt"),
            "--keyring-backend",
            "test",
            "--home",
            "/home/aura",
            "--chain-id",
            "aura-local-1",
            "--gas",
            "auto",
            "--gas-adjustment",
            "1.5",
            "--gas-prices",
            "0.025uakt",
            "--yes",
            "--output",
            "json",
        ])
        .output()
        .expect("docker runs");
    assert!(
        output.status.success(),
        "funding {address} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The ports of one call on the localnet whose context names `keys`.
fn call(port_set: &PortSet, keys: Vec<NamedKey>) -> (CallPorts, CallLife) {
    let context = Rc::new(CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: keys,
        cancellation: Cancellation::new(),
    }));

    port_set.for_call(CallBinding {
        network: Network::built_in(LOCALNET),
        context,
    })
}

fn named(label: &str) -> NamedKey {
    NamedKey {
        label: KeyLabel::parse(label).unwrap(),
        public_key: substitute_public_key(label),
        delegated: None,
    }
}

fn address(label: &str) -> String {
    substitute_public_key(label).address().to_string()
}

fn uakt(amount: u128) -> Coin {
    Coin {
        denom: "uakt".to_owned(),
        amount: amount.to_string(),
    }
}

/// The uakt `label` holds, by its account's balances.
async fn balance(chain: &ChainRead, label: &str) -> u128 {
    let request = aura_chain_sdk::cosmos::bank::v1beta1::QueryBalanceRequest {
        address: address(label),
        denom: "uakt".to_owned(),
    };
    let method: QueryMethod<_, aura_chain_sdk::cosmos::bank::v1beta1::QueryBalanceResponse> =
        QueryMethod::new("/cosmos.bank.v1beta1.Query/Balance");

    chain
        .query(method, &request)
        .await
        .unwrap()
        .balance
        .map_or(0, |coin| coin.amount.parse().unwrap())
}

/// Waits until the chain has an account of `label`, at most 30 s.
async fn account_appears(chain: &ChainRead, label: &str) {
    for _ in 0..60 {
        if chain
            .account(&substitute_public_key(label).address())
            .await
            .unwrap()
            .is_some()
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    panic!("no account of {label} appeared");
}

/// Signs and sends `messages` by `signers` at the gas of their simulation, and prints both.
async fn sent(
    ports: &CallPorts,
    what: &str,
    signers: &[&str],
    messages: Vec<TxMessage>,
) -> Submitted {
    let labels: Vec<KeyLabel> = signers
        .iter()
        .map(|label| KeyLabel::parse(label).unwrap())
        .collect();
    let estimate = ports
        .chain
        .reading()
        .estimate(&labels, &messages)
        .await
        .unwrap_or_else(|error| panic!("{what}: {error:?}"));
    let submitted = ports
        .chain
        .submit(&labels, messages, &estimate)
        .await
        .unwrap_or_else(|error| panic!("{what}: {error:?}"));
    eprintln!(
        "{what}: simulated {} gas, wanted {}, used {} in the block, fee {} uakt",
        estimate.gas_used(),
        submitted.gas_wanted,
        submitted.gas_used,
        submitted.fee.amount
    );

    submitted
}

#[test]
#[ignore = "needs the running ax localnet aura-local-1"]
fn a_delegated_key_and_two_signers_on_the_localnet() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(on_the_localnet());
}

async fn on_the_localnet() {
    let suffix = suffix();
    let active = format!("lnt-{suffix}-active");
    let other = format!("lnt-{suffix}-other");
    let delegated = format!("lnt-{suffix}-deploy");
    let identity = format!("lnt-{suffix}");
    let scope = Delegation {
        identity: identity.clone(),
        messages: vec![SEND.to_owned()],
    };
    let signer = Rc::new(
        SubstituteSigner::with_keys(&[&active, &other]).delegating(&delegated, scope.clone()),
    );
    let port_set = PortSet::new(SimplePorts {
        network: Rc::new(SystemNetwork::new(SystemNetworkOptions::default()).unwrap()),
        clock: Arc::new(SystemClock::new()),
        signer,
    });
    eprintln!("keys {active}, {other} and {delegated}; identity {identity}");

    let (reading, _reading_life) = call(&port_set, Vec::new());
    let chain = reading.chain.reading();
    fund(&address(&active), 20_000_000);
    account_appears(&chain, &active).await;
    fund(&address(&other), 5_000_000);
    account_appears(&chain, &other).await;

    // The identity whose active key the delegated key acts for, and the grants of that key.
    let (ports, _life) = call(&port_set, vec![named(&active), named(&other)]);
    sent(
        &ports,
        "MsgCreateIdentity",
        &[&active],
        vec![TxMessage::of(&MsgCreateIdentity {
            control_key: address(&active),
            name: identity.clone(),
            active_key: address(&active),
        })],
    )
    .await;
    let authorization = TxMessage::of(&GenericAuthorization {
        msg: SEND.to_owned(),
    });
    let basic = TxMessage::of(&BasicAllowance {
        spend_limit: vec![uakt(SPEND_LIMIT)],
        expiration: None,
    });
    let allowance = TxMessage::of(&AllowedMsgAllowance {
        allowance: Some(basic.as_any().clone()),
        allowed_messages: vec![EXEC.to_owned()],
    });
    sent(
        &ports,
        "MsgGrant and MsgGrantAllowance",
        &[&active],
        vec![
            TxMessage::of(&MsgGrant {
                granter: address(&active),
                grantee: address(&delegated),
                grant: Some(Grant {
                    authorization: Some(authorization.as_any().clone()),
                    expiration: None,
                }),
            }),
            TxMessage::of(&MsgGrantAllowance {
                granter: address(&active),
                grantee: address(&delegated),
                allowance: Some(allowance.as_any().clone()),
            }),
        ],
    )
    .await;

    // The delegated key's MsgExec, its fee from the allowance.
    let resolved = chain
        .delegated(&KeyLabel::parse(&delegated).unwrap(), scope)
        .await
        .unwrap();
    assert_eq!(resolved.acts_for.to_string(), address(&active));
    let delegated_key = NamedKey {
        delegated: Some(resolved),
        ..named(&delegated)
    };
    let active_before = balance(&chain, &active).await;
    let other_before = balance(&chain, &other).await;
    let (as_delegated, _delegated_life) = call(&port_set, vec![delegated_key]);
    let submitted = sent(
        &as_delegated,
        "MsgExec of one MsgSend by the delegated key",
        &[&delegated],
        vec![TxMessage::of(&MsgSend {
            from_address: address(&active),
            to_address: address(&other),
            amount: vec![uakt(1)],
        })],
    )
    .await;
    let fee: u128 = submitted.fee.amount.as_str().parse().unwrap();
    assert_eq!(balance(&chain, &active).await, active_before - fee - 1);
    assert_eq!(balance(&chain, &other).await, other_before + 1);
    assert_eq!(balance(&chain, &delegated).await, 0);
    let left = chain
        .query(
            ALLOWANCE,
            &QueryAllowanceRequest {
                granter: address(&active),
                grantee: address(&delegated),
            },
        )
        .await
        .unwrap()
        .allowance
        .unwrap()
        .allowance
        .unwrap();
    let allowed = <AllowedMsgAllowance as prost::Message>::decode(left.value.as_ref()).unwrap();
    let basic =
        <BasicAllowance as prost::Message>::decode(allowed.allowance.unwrap().value.as_ref())
            .unwrap();
    assert_eq!(basic.spend_limit, [uakt(SPEND_LIMIT - fee)]);

    // A transaction of two signers: the first pays.
    let (both, _both_life) = call(&port_set, vec![named(&active), named(&other)]);
    let sequences = |label: &str| {
        let chain = both.chain.reading();
        let key = substitute_public_key(label).address();
        async move { chain.account(&key).await.unwrap().unwrap().sequence }
    };
    let before = (sequences(&active).await, sequences(&other).await);
    let other_balance = balance(&chain, &other).await;
    let submitted = sent(
        &both,
        "two MsgSend by two signers",
        &[&other, &active],
        vec![
            TxMessage::of(&MsgSend {
                from_address: address(&other),
                to_address: address(&active),
                amount: vec![uakt(1)],
            }),
            TxMessage::of(&MsgSend {
                from_address: address(&active),
                to_address: address(&other),
                amount: vec![uakt(1)],
            }),
        ],
    )
    .await;
    let fee: u128 = submitted.fee.amount.as_str().parse().unwrap();
    assert_eq!(
        (sequences(&active).await, sequences(&other).await),
        (before.0 + 1, before.1 + 1)
    );
    assert_eq!(balance(&chain, &other).await, other_balance - fee);
}
