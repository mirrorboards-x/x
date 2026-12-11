//! The chain port and the routers on the shared `ax` localnet `aura-local-1` (x-spec, decisions
//! X-28 to X-31), through the system's network and clock:
//!
//! - the chain port alone: a delegated key's `MsgExec` whose fee the allowance of the active key
//!   it acts for pays, and a transaction of two signers;
//! - the terminal's routers through the call flow: `grant create`, a service the delegated key
//!   creates, `grant renew`, the replacement of the active key with its grants moved, a service
//!   the delegated key creates for the new active key, `grant revoke`, the delegated key refused
//!   after it, and the replacement of the control key.
//!
//! It needs the running localnet (RPC at `http://localhost:26657`, validator container
//! `ax-aura-local-1-validator-0`, whose keyring holds the funded key `tenant`), so it is ignored
//! by default:
//!
//! ```sh
//! cargo test -p x-host-terminal --test localnet -- --ignored --nocapture
//! ```
//!
//! It acts with fresh keys of random labels, funds them from `tenant` (the first test with the
//! node's own CLI in the validator container, the second with `ax fund`, and the second funds the
//! hosting account of its identity with the deposits of its services too), creates identities of
//! random names and stops, restarts or reconfigures nothing. It prints the gas and fees it
//! measured.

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
};
use x_core::network::LOCALNET;
use x_core::{
    CallContext, CallContextOptions, Cancellation, Delegation, KeyLabel, NamedKey, Network,
};
use x_ports::chain::grants::ALLOWANCE;
use x_ports::chain::{ChainRead, QueryMethod, Submitted, TxMessage};
use x_ports::port_set::{CallBinding, CallLife, CallPorts, PortSet, SimplePorts};
use x_ports_substitute::SubstituteSigner;
use x_ports_substitute::signer::substitute_public_key;
use x_ports_system::{
    SystemClock, SystemConnection, SystemConnectionOptions, SystemFiles, SystemNetwork,
    SystemNetworkOptions, SystemRandomness,
};

const VALIDATOR: &str = "ax-aura-local-1-validator-0";

const SEND: &str = "/cosmos.bank.v1beta1.MsgSend";
const EXEC: &str = "/cosmos.authz.v1beta1.MsgExec";

/// The deposit of a service on the localnet, in uakt.
const SERVICE_DEPOSIT: u128 = 1_000_000;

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
        hosting_exec_messages: Vec::new(),
    };
    let signer = Rc::new(
        SubstituteSigner::with_keys(&[&active, &other]).delegating(&delegated, scope.clone()),
    );
    let port_set = PortSet::new(SimplePorts {
        network: Rc::new(SystemNetwork::new(SystemNetworkOptions::default()).unwrap()),
        clock: Arc::new(SystemClock::new()),
        files: Rc::new(SystemFiles::new()),
        connection: Rc::new(SystemConnection::new(SystemConnectionOptions::default()).unwrap()),
        randomness: Arc::new(SystemRandomness::new()),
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

/// The topology of the shared localnet, for `ax fund`.
const CHAIN_YAML: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../../mirrorboards-aura/aura-dev/localnet/chain.yaml"
);

/// The program `ax` of the localnet.
const AX: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../../mirrorboards-aura/aura-ax/bin/ax"
);

/// Sends `amount` uakt from the network's `tenant` to `address` with `ax fund`, which waits for
/// its block.
fn ax_fund(address: &str, amount: u128) {
    let output = Command::new(AX)
        .args(["fund", "-f", CHAIN_YAML, address, &format!("{amount}uakt")])
        .output()
        .expect("ax runs");
    assert!(
        output.status.success(),
        "ax fund {address} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// One call of the flow on the localnet with `request`, acting with `key`, consent given.
async fn called(
    flow: &x_flow::CallFlow,
    operation: &str,
    request: serde_json::Value,
    key: Option<&str>,
) -> Result<serde_json::Value, korea_core::neutral::CallError> {
    flow.call(x_flow::CallOptions {
        operation_id: operation.to_owned(),
        request,
        network: Some(LOCALNET.to_owned()),
        key: key.map(|label| KeyLabel::parse(label).unwrap()),
        cancellation: Cancellation::new(),
        person: x_flow::PersonAtHost {
            show_who_acts: None,
            consent: x_flow::Consent::GivenInAdvance,
        },
    })
    .await
}

/// Prints the transaction `what` of a response: its gas and fee.
fn measured(what: &str, transaction: &serde_json::Value) {
    eprintln!(
        "{what}: gas wanted {}, used {} in the block, fee {} uakt, {}",
        transaction["gas_wanted"],
        transaction["gas_used"],
        transaction["fee"]["amount"],
        transaction["hash"]
    );
}

#[test]
#[ignore = "needs the running ax localnet aura-local-1"]
fn grants_and_a_key_replacement_on_the_localnet() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(grants_and_a_replacement());
}

async fn grants_and_a_replacement() {
    use serde_json::json;

    const CREATE_SERVICE: &str = "/aura.service.v1.MsgCreateService";
    let suffix = suffix();
    let identity = format!("lng-{suffix}");
    let control = format!("lng-{suffix}-control");
    let active = format!("lng-{suffix}-active");
    let renewed_active = format!("lng-{suffix}-active2");
    let renewed_control = format!("lng-{suffix}-control2");
    let delegated = format!("lng-{suffix}-deploy");
    let signer = Rc::new(
        SubstituteSigner::with_keys(&[&control, &active, &renewed_active, &renewed_control])
            .delegating(
                &delegated,
                Delegation {
                    identity: identity.clone(),
                    messages: vec![CREATE_SERVICE.to_owned()],
                    hosting_exec_messages: Vec::new(),
                },
            ),
    );
    let flow = x_host_terminal::with_the_terminals_routers(x_flow::CallFlow::new(
        SimplePorts {
            network: Rc::new(SystemNetwork::new(SystemNetworkOptions::default()).unwrap()),
            clock: Arc::new(SystemClock::new()),
            files: Rc::new(SystemFiles::new()),
            connection: Rc::new(SystemConnection::new(SystemConnectionOptions::default()).unwrap()),
            randomness: Arc::new(SystemRandomness::new()),
            signer,
        },
        Network::built_in_networks(),
    ));
    eprintln!("identity {identity}, keys {control}, {active}, {delegated}");
    ax_fund(&address(&control), 50_000_000);

    let created = called(
        &flow,
        "identity.command.create",
        json!({"name": identity, "active_key": active, "active_key_funds": "20000000"}),
        Some(&control),
    )
    .await
    .unwrap();
    measured("identity create", &created["transaction"]);
    // The deposit of a service comes from the hosting account of the identity (SV-9), so the
    // account is funded with exactly the deposits of the two services the delegated key
    // creates: the third creation is refused after the revocation, before anything is
    // simulated, so it takes none.
    let identity_id: u64 = created["id"].as_str().unwrap().parse().unwrap();
    ax_fund(
        &x_ports::chain::identity::hosting_account(identity_id).to_string(),
        2 * SERVICE_DEPOSIT,
    );

    let term = SystemTime::now()
        .checked_add(Duration::from_secs(30 * 86_400))
        .unwrap()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let expires = x_ports::clock::UnixTime {
        seconds: i64::try_from(term).unwrap(),
        nanoseconds: 0,
    }
    .to_string();
    let granted = called(
        &flow,
        "grant.command.create",
        json!({"grantee": address(&delegated), "spend_limit": "2000000uakt", "expires": expires}),
        Some(&active),
    )
    .await
    .unwrap();
    measured("grant create", &granted["transaction"]);

    let service = |name: &str| {
        json!({"address": format!("{identity}:{name}"), "kind": "xmcp",
               "capabilities_hash": "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae"})
    };
    let first = called(
        &flow,
        "service.command.create",
        service("first"),
        Some(&delegated),
    )
    .await
    .unwrap();
    measured("service create by the delegated key", &first["transaction"]);

    let renewed = called(
        &flow,
        "grant.command.renew",
        json!({"spend_limit": "3000000uakt"}),
        Some(&active),
    )
    .await
    .unwrap();
    measured("grant renew", &renewed["transaction"]);

    let plan = called(
        &flow,
        "identity.key.query.replace",
        json!({"name": identity, "role": "active", "new_key": renewed_active,
               "new_key_funds": "5000000", "replaced_key": active}),
        Some(&control),
    )
    .await
    .unwrap();
    eprintln!(
        "identity key replace, active: the plan assumes {} gas wanted for {} moved grants and {} \
         moved allowances",
        plan["replacement_plan"]["gas"],
        plan["moved_grants"].as_array().unwrap().len(),
        plan["moved_allowances"].as_array().unwrap().len()
    );
    let replaced = called(
        &flow,
        "identity.key.command.replace",
        json!({"name": identity, "role": "active", "new_key": renewed_active,
               "new_key_funds": "5000000", "replaced_key": active}),
        Some(&control),
    )
    .await
    .unwrap();
    measured(
        "identity key replace, active: the funding",
        &replaced["funding"],
    );
    measured(
        "identity key replace, active: the replacement of three signers",
        &replaced["replacement"],
    );
    let shown = called(
        &flow,
        "identity.query.show",
        json!({"name": identity}),
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        shown["identity"]["active_key"],
        json!(address(&renewed_active))
    );
    let listed = called(
        &flow,
        "grant.query.list",
        json!({"grantee": address(&delegated)}),
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        listed["grants"][0]["granter"],
        json!(address(&renewed_active))
    );
    assert_eq!(
        listed["allowances"][0]["granter"],
        json!(address(&renewed_active))
    );

    let second = called(
        &flow,
        "service.command.create",
        service("second"),
        Some(&delegated),
    )
    .await
    .unwrap();
    measured(
        "service create by the delegated key for the new active key",
        &second["transaction"],
    );

    let revoked = called(
        &flow,
        "grant.command.revoke",
        json!({"grantee": address(&delegated)}),
        Some(&renewed_active),
    )
    .await
    .unwrap();
    measured("grant revoke", &revoked["transaction"]);
    let refused = called(
        &flow,
        "service.command.create",
        service("third"),
        Some(&delegated),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "approval_out_of_scope", "{}", refused.message);
    eprintln!("after the revocation: {}", refused.message);

    let control_replaced = called(
        &flow,
        "identity.key.command.replace",
        json!({"name": identity, "role": "control", "new_key": renewed_control,
               "new_key_funds": "1000000"}),
        Some(&control),
    )
    .await
    .unwrap();
    measured(
        "identity key replace, control: the replacement of two signers",
        &control_replaced["replacement"],
    );
    let shown = called(
        &flow,
        "identity.query.show",
        json!({"name": identity}),
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        shown["identity"]["control_key"],
        json!(address(&renewed_control))
    );
}
