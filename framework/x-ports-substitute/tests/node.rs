//! The substitute node answers as the chain does where `x` sees it (x-spec, "Porty zastępcze"):
//! the ante handler in the SDK's order, which writes nothing when it fails; a `MsgSend` its
//! sender does not sign refused by the ante handler, never in the block; a simulation without a
//! fee that uses less gas than the block; a transaction past its gas limit refused in the block
//! with the SDK's `out of gas`, its fee kept, the ante handler's events in its result and its
//! messages undone, unless its ante handler itself runs out of gas, which writes nothing; the
//! public keys of every signer checked before any sequence; and a deleted identity that refuses
//! an acceptance with the module's `identity deleted`. Natively and as WASM:
//! `bin/test-scenarios.sh framework/x-ports-substitute node`.

use aura_chain_sdk::aura::identity::v1::{KeyRole, MsgAcceptKey, MsgCreateIdentity};
use aura_chain_sdk::cosmos::bank::v1beta1::MsgSend;
use aura_chain_sdk::cosmos::base::abci::v1beta1::GasInfo;
use aura_chain_sdk::cosmos::base::v1beta1::Coin;
use aura_chain_sdk::cosmos::crypto::secp256k1::PubKey;
use aura_chain_sdk::cosmos::tx::signing::v1beta1::SignMode;
use aura_chain_sdk::cosmos::tx::v1beta1::mode_info::{Single, Sum};
use aura_chain_sdk::cosmos::tx::v1beta1::{
    AuthInfo, Fee, ModeInfo, SignDoc, SignerInfo, SimulateRequest, SimulateResponse, TxBody, TxRaw,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use pbjson_types::Any;
use prost::{Message, Name};
use serde_json::{Value, json};
use std::rc::Rc;

use aura_chain_sdk::cosmos::authz::v1beta1::{
    GenericAuthorization, Grant, GrantAuthorization, MsgExec, MsgGrant, MsgRevoke,
    QueryGranteeGrantsRequest,
};
use aura_chain_sdk::cosmos::feegrant::v1beta1::{
    AllowedMsgAllowance, BasicAllowance, MsgGrantAllowance, MsgRevokeAllowance,
    QueryAllowanceRequest,
};
use pbjson_types::Timestamp;
use x_core::network::LOCALNET;
use x_core::{
    CallContext, CallContextOptions, Cancellation, Delegated, Delegation, KeyLabel, NamedKey,
    Network,
};
use x_ports::chain::delegation::OUTSIDE_AUTHZ;
use x_ports::chain::grants::{ALLOWANCE, GRANTEE_GRANTS};
use x_ports::chain::{ChainError, Submitted, TxMessage};
use x_ports::clock::UnixTime;
use x_ports::network::HttpAnswer;
use x_ports::port_set::{CallBinding, CallLife, CallPorts, PortSet, SimplePorts};
use x_ports::signer::{Approval, Signer as _, TransactionSigner};
use x_ports_substitute::chain_node::{
    BLOCK_INTERVAL_SECONDS, GAS_OF_THE_ANTE_HANDLER, GAS_OF_THE_FEE_DEDUCTION, NodeAccount,
};
use x_ports_substitute::clock::START_SECONDS;
use x_ports_substitute::network::{ReceivedCall, ServerAnswer, SubstituteServer as _};
use x_ports_substitute::signer::substitute_public_key;
use x_ports_substitute::{ExampleWorld, SubstituteSigner};
use x_scenario::scenario;

/// A message as a transaction's body holds it.
fn any_of<M: Message + Name>(message: &M) -> Any {
    Any {
        type_url: M::type_url(),
        value: message.encode_to_vec().into(),
    }
}

/// A `MsgSend` of 1 uakt from the test key `from` to the test key `to`.
fn send_one(from: &str, to: &str) -> Any {
    any_of(&MsgSend {
        from_address: substitute_public_key(from).address().to_string(),
        to_address: substitute_public_key(to).address().to_string(),
        amount: vec![Coin {
            denom: "uakt".to_owned(),
            amount: "1".to_owned(),
        }],
    })
}

/// What a transaction of a test is: who signs it, at which account number and sequence, and
/// what it pays.
struct TxOf<'a> {
    signer: &'a str,
    account_number: u64,
    sequence: u64,
    fee: &'a str,
    gas_limit: u64,
}

/// The `TxRaw` of `messages` signed by the test key `tx.signer` for `aura-local-1`, or with an
/// empty signature for a simulation when `signed` is false.
async fn tx_bytes(tx: &TxOf<'_>, messages: Vec<Any>, signed: bool) -> Vec<u8> {
    let public_key = substitute_public_key(tx.signer);
    let body = TxBody {
        messages,
        ..Default::default()
    };
    let signer_info = SignerInfo {
        public_key: Some(any_of(&PubKey {
            key: public_key.as_bytes().to_vec().into(),
        })),
        mode_info: Some(ModeInfo {
            sum: Some(Sum::Single(Single {
                mode: SignMode::Direct as i32,
            })),
        }),
        sequence: tx.sequence,
    };
    let auth_info = AuthInfo {
        signer_infos: vec![signer_info],
        fee: Some(Fee {
            amount: vec![Coin {
                denom: "uakt".to_owned(),
                amount: tx.fee.to_owned(),
            }],
            gas_limit: tx.gas_limit,
            ..Default::default()
        }),
        ..Default::default()
    };
    let sign_doc = SignDoc {
        body_bytes: body.encode_to_vec().into(),
        auth_info_bytes: auth_info.encode_to_vec().into(),
        chain_id: "aura-local-1".to_owned(),
        account_number: tx.account_number,
    };
    let signature = if signed {
        SubstituteSigner::with_keys(&[tx.signer])
            .approve(Approval::Transaction {
                signers: vec![TransactionSigner {
                    public_key,
                    sign_doc: sign_doc.clone(),
                }],
            })
            .await
            .unwrap()
            .signatures[0]
            .signature
            .0
            .to_vec()
    } else {
        Vec::new()
    };

    TxRaw {
        body_bytes: sign_doc.body_bytes,
        auth_info_bytes: sign_doc.auth_info_bytes,
        signatures: vec![signature.into()],
    }
    .encode_to_vec()
}

/// The `result` of the JSON-RPC call `method` with `params` to the world's node.
fn call(world: &ExampleWorld, method: &str, params: Value) -> Value {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let answer = world.node.answer(&ReceivedCall {
        method: "POST".to_owned(),
        address: "http://localhost:26657".to_owned(),
        content_type: "application/json".to_owned(),
        headers: Vec::new(),
        body: serde_json::to_vec(&body).unwrap(),
        changing: method == "broadcast_tx_sync",
    });
    let ServerAnswer::Answer(HttpAnswer { body, .. }) = answer else {
        panic!("the node did not answer {method}");
    };

    serde_json::from_slice::<Value>(&body).unwrap()["result"].clone()
}

/// The answer of `check_tx` to a broadcast of `tx`.
fn broadcast(world: &ExampleWorld, tx: &[u8]) -> Value {
    call(world, "broadcast_tx_sync", json!({"tx": BASE64.encode(tx)}))
}

/// The block's `tx_result` of the transaction a broadcast's answer names.
fn tx_result(world: &ExampleWorld, checked: &Value) -> Value {
    let hash = hex::decode(checked["hash"].as_str().unwrap()).unwrap();

    call(world, "tx", json!({"hash": BASE64.encode(hash)}))["tx_result"].clone()
}

/// The gas a simulation of `tx` used.
fn simulated_gas(world: &ExampleWorld, tx: Vec<u8>) -> u64 {
    let request = SimulateRequest {
        tx_bytes: tx.into(),
        ..Default::default()
    };
    let answer = call(
        world,
        "abci_query",
        json!({
            "path": "/cosmos.tx.v1beta1.Service/Simulate",
            "data": hex::encode(request.encode_to_vec()),
        }),
    );
    let value = BASE64
        .decode(answer["response"]["value"].as_str().unwrap())
        .unwrap();
    let response = SimulateResponse::decode(value.as_slice()).unwrap();

    response.gas_info.map(|gas: GasInfo| gas.gas_used).unwrap()
}

/// `bob`'s first transaction in the world: account 8, sequence 0, 25000000 uakt.
fn bobs(fee: &'static str, gas_limit: u64) -> TxOf<'static> {
    TxOf {
        signer: "bob",
        account_number: 8,
        sequence: 0,
        fee,
        gas_limit,
    }
}

/// The ante handler takes the fee before it checks the sequence, as the SDK's does: a payer who
/// cannot pay, at a wrong sequence, is refused for the fee.
#[scenario]
async fn the_fee_is_taken_before_the_sequence_is_checked() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    world.node.set_account(
        &bob,
        NodeAccount::base(8, 0, vec![("uakt".to_owned(), 3_749)]),
    );
    let tx = TxOf {
        sequence: 5,
        ..bobs("3750", 150_000)
    };

    let checked = broadcast(
        &world,
        &tx_bytes(&tx, vec![send_one("bob", "alice")], true).await,
    );

    assert_eq!(
        (checked["codespace"].clone(), checked["code"].clone()),
        (json!("sdk"), json!(5))
    );
}

/// A refusal of the ante handler writes nothing: the fee it took before the sequence is back.
#[scenario]
async fn an_ante_handler_that_refuses_writes_nothing() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    let tx = TxOf {
        sequence: 5,
        ..bobs("3750", 150_000)
    };

    let checked = broadcast(
        &world,
        &tx_bytes(&tx, vec![send_one("bob", "alice")], true).await,
    );

    assert_eq!(
        (checked["codespace"].clone(), checked["code"].clone()),
        (json!("sdk"), json!(32))
    );
    let account = world.node.account(&bob).unwrap();
    assert_eq!(
        (account.sequence, account.balances),
        (0, vec![("uakt".to_owned(), 25_000_000)])
    );
    assert!(world.node.delivered_fees().is_empty());
}

/// A `MsgSend` its sender does not sign is the ante handler's refusal, never the block's: beside
/// another message of the signer it is a signer without a signature, and alone its sender is a
/// signer whose public key the signer info does not hold. Nothing is written, the sender's
/// balance included.
#[scenario]
async fn a_send_its_sender_does_not_sign_is_refused_by_the_ante_handler() {
    let world = ExampleWorld::new();
    let alice = substitute_public_key("alice").address();
    let bob = substitute_public_key("bob").address();
    let create = any_of(&MsgCreateIdentity {
        control_key: bob.to_string(),
        name: "beta-team".to_owned(),
        active_key: bob.to_string(),
    });

    let beside = broadcast(
        &world,
        &tx_bytes(
            &bobs("3750", 150_000),
            vec![create, send_one("alice", "bob")],
            true,
        )
        .await,
    );
    let alone = broadcast(
        &world,
        &tx_bytes(&bobs("3750", 150_000), vec![send_one("alice", "bob")], true).await,
    );

    assert_eq!(
        (beside["codespace"].clone(), beside["code"].clone()),
        (json!("sdk"), json!(4))
    );
    assert!(
        beside["log"]
            .as_str()
            .unwrap()
            .starts_with("wrong number of signers; expected 2, got 1"),
        "{beside}"
    );
    assert_eq!(
        (alone["codespace"].clone(), alone["code"].clone()),
        (json!("sdk"), json!(8))
    );
    assert!(
        alone["log"]
            .as_str()
            .unwrap()
            .starts_with(&format!("pubKey does not match signer address {alice}")),
        "{alone}"
    );
    assert!(world.node.delivered_fees().is_empty());
    assert_eq!(
        world.node.account(&alice).unwrap().balances,
        vec![("uakt".to_owned(), 1_000_000_000)]
    );
}

/// A simulation without a fee leaves out the gas of taking it, which the block uses, as on the
/// chain: the ante handler takes no zero fee.
#[scenario]
async fn a_simulation_without_a_fee_uses_less_gas_than_one_with_a_fee() {
    let world = ExampleWorld::new();
    let messages = || vec![send_one("bob", "alice")];

    let without = simulated_gas(&world, tx_bytes(&bobs("0", 0), messages(), false).await);
    let with = simulated_gas(&world, tx_bytes(&bobs("1", 0), messages(), false).await);

    assert_eq!(with - without, GAS_OF_THE_FEE_DEDUCTION);
}

/// A transaction whose messages use more gas than its limit, past the ante handler's, is
/// refused in the block with the SDK's `out of gas`: the block keeps its fee and moves its
/// sequence on, its result holds the ante handler's events, and its messages change nothing.
#[scenario]
async fn a_transaction_past_its_gas_limit_runs_out_of_gas_in_the_block() {
    let world = ExampleWorld::new();
    let alice = substitute_public_key("alice").address();
    let bob = substitute_public_key("bob").address();

    let checked = broadcast(
        &world,
        &tx_bytes(
            &bobs("3750", GAS_OF_THE_ANTE_HANDLER),
            vec![send_one("bob", "alice")],
            true,
        )
        .await,
    );
    let result = tx_result(&world, &checked);

    assert_eq!(checked["code"], json!(0));
    assert_eq!(
        (result["codespace"].clone(), result["code"].clone()),
        (json!("sdk"), json!(11))
    );
    assert!(
        result["log"]
            .as_str()
            .unwrap()
            .starts_with("out of gas in location: WriteFlat; gasWanted: 30000, gasUsed: 100000"),
        "{result}"
    );
    let ante_events: Vec<Value> = result["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|event| event["type"] == "tx")
        .map(|event| event["attributes"][0]["key"].clone())
        .collect();
    assert_eq!(
        ante_events,
        [json!("fee"), json!("acc_seq"), json!("signature")]
    );
    let fee_payer = result["events"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|event| event["attributes"].as_array().unwrap())
        .find(|attribute| attribute["key"] == "fee_payer")
        .map(|attribute| attribute["value"].clone());
    assert_eq!(fee_payer, Some(json!(bob.to_string())), "{result}");
    let account = world.node.account(&bob).unwrap();
    assert_eq!(
        (account.sequence, account.balances),
        (1, vec![("uakt".to_owned(), 25_000_000 - 3_750)])
    );
    assert_eq!(
        world.node.account(&alice).unwrap().balances,
        vec![("uakt".to_owned(), 1_000_000_000)]
    );
    assert_eq!(world.node.delivered_fees().len(), 1);
}

/// A transaction whose limit even its ante handler's gas passes is refused by the ante handler
/// with the SDK's `out of gas`, at `check_tx` as on the chain: nothing is written, no fee and
/// no sequence, and nothing reaches a block.
#[scenario]
async fn an_ante_handler_past_the_gas_limit_writes_nothing() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();

    let checked = broadcast(
        &world,
        &tx_bytes(
            &bobs("3750", GAS_OF_THE_ANTE_HANDLER - 1),
            vec![send_one("bob", "alice")],
            true,
        )
        .await,
    );

    assert_eq!(
        (checked["codespace"].clone(), checked["code"].clone()),
        (json!("sdk"), json!(11))
    );
    assert!(
        checked["log"]
            .as_str()
            .unwrap()
            .starts_with("out of gas in location: WriteFlat; gasWanted: 29999, gasUsed: 30000"),
        "{checked}"
    );
    let account = world.node.account(&bob).unwrap();
    assert_eq!(
        (account.sequence, account.balances),
        (0, vec![("uakt".to_owned(), 25_000_000)])
    );
    assert!(world.node.delivered_fees().is_empty());
}

/// The ante handler checks the public key of every signer before the sequence of any, as the
/// SDK's `SetPubKeyDecorator` runs before its `SigVerificationDecorator`: a transaction whose
/// first signer is at a wrong sequence and whose second signer's info holds another key is
/// refused for the key.
#[scenario]
async fn the_public_keys_of_every_signer_are_checked_before_any_sequence() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    let create = any_of(&MsgCreateIdentity {
        control_key: bob.to_string(),
        name: "beta-team".to_owned(),
        active_key: bob.to_string(),
    });
    let signer_info = |key: &str, sequence: u64| SignerInfo {
        public_key: Some(any_of(&PubKey {
            key: substitute_public_key(key).as_bytes().to_vec().into(),
        })),
        mode_info: Some(ModeInfo {
            sum: Some(Sum::Single(Single {
                mode: SignMode::Direct as i32,
            })),
        }),
        sequence,
    };
    let tx = TxRaw {
        body_bytes: TxBody {
            messages: vec![create, send_one("alice", "bob")],
            ..Default::default()
        }
        .encode_to_vec()
        .into(),
        auth_info_bytes: AuthInfo {
            // `bob` at a wrong sequence, and `carol`'s key in `alice`'s place.
            signer_infos: vec![signer_info("bob", 5), signer_info("carol", 3)],
            fee: Some(Fee {
                amount: vec![Coin {
                    denom: "uakt".to_owned(),
                    amount: "3750".to_owned(),
                }],
                gas_limit: 300_000,
                ..Default::default()
            }),
            ..Default::default()
        }
        .encode_to_vec()
        .into(),
        signatures: vec![vec![1; 64].into(), vec![1; 64].into()],
    };

    let checked = broadcast(&world, &tx.encode_to_vec());

    assert_eq!(
        (checked["codespace"].clone(), checked["code"].clone()),
        (json!("sdk"), json!(8))
    );
    assert!(
        checked["log"]
            .as_str()
            .unwrap()
            .contains("with signer index: 1"),
        "{checked}"
    );
}

/// A deleted identity is a tombstone: an acceptance of a role of it is refused in the block with
/// the module's `identity deleted`, as `liveIdentityByName` refuses it.
#[scenario]
async fn a_deleted_identity_refuses_an_acceptance() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    let control = substitute_public_key("delta-control").address();
    world.aura.add_identity("delta-team", &control, &control);
    world.aura.offer_key("delta-team", KeyRole::Control, &bob);
    world.aura.delete_identity("delta-team");
    let accept = any_of(&MsgAcceptKey {
        key: bob.to_string(),
        name: "delta-team".to_owned(),
        role: KeyRole::Control as i32,
    });

    let checked = broadcast(
        &world,
        &tx_bytes(&bobs("3750", 150_000), vec![accept], true).await,
    );
    let result = tx_result(&world, &checked);

    assert_eq!(
        (result["codespace"].clone(), result["code"].clone()),
        (json!("identity"), json!(11))
    );
    assert!(
        result["log"]
            .as_str()
            .unwrap()
            .ends_with("identity deleted"),
        "{result}"
    );
}

/// The keys of the scenarios of `x/authz` and `x/feegrant`: `alice` grants, `bob` is a grantee
/// that signs its own `MsgExec`, and `deploy` a delegated key of `acme`, whose active key is
/// `alice`, whose transactions the chain port wraps and whose fee `alice`'s allowance pays.
fn grant_world() -> (ExampleWorld, Rc<SubstituteSigner>) {
    let world = ExampleWorld::new();
    let signer = Rc::new(SubstituteSigner::with_keys(&["alice", "bob"]).delegating(
        "deploy",
        Delegation {
            identity: "acme".to_owned(),
            messages: vec![MsgSend::type_url()],
        },
    ));

    (world, signer)
}

/// The ports of one call on the localnet whose context names the test keys `labels`;
/// `deploy` acts for `alice`.
fn ports_naming(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    labels: &[&str],
) -> (CallPorts, CallLife) {
    let named_keys = labels
        .iter()
        .map(|text| NamedKey {
            label: KeyLabel::parse(text).unwrap(),
            public_key: substitute_public_key(text),
            delegated: (*text == "deploy").then(|| Delegated {
                delegation: Delegation {
                    identity: "acme".to_owned(),
                    messages: vec![MsgSend::type_url()],
                },
                acts_for: substitute_public_key("alice").address(),
            }),
        })
        .collect();
    let context = Rc::new(CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys,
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

/// `messages` signed by `key`, simulated first; the refusal of the simulation, or what a block
/// gave.
async fn by(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    key: &str,
    messages: Vec<TxMessage>,
) -> Result<Submitted, ChainError> {
    let (ports, _life) = ports_naming(world, signer, &[key]);
    let labels = [KeyLabel::parse(key).unwrap()];
    let estimate = ports.chain.reading().estimate(&labels, &messages).await?;

    ports.chain.submit(&labels, messages, &estimate).await
}

/// The log and the code of a refusal of the chain.
fn refusal(outcome: Result<Submitted, ChainError>) -> (String, u32, String) {
    let error = outcome.expect_err("the chain refused");
    let refusal = error
        .refusal()
        .unwrap_or_else(|| panic!("no refusal of the chain: {error:?}"));

    (refusal.codespace.clone(), refusal.code, refusal.log.clone())
}

fn address(key: &str) -> String {
    substitute_public_key(key).address().to_string()
}

fn uakt(amount: u128) -> Coin {
    Coin {
        denom: "uakt".to_owned(),
        amount: amount.to_string(),
    }
}

/// `alice`'s grant of `MsgSend` to `grantee`, until `until` or until revoked.
fn grant_of_send(grantee: &str, until: Option<i64>) -> TxMessage {
    TxMessage::of(&MsgGrant {
        granter: address("alice"),
        grantee: address(grantee),
        grant: Some(Grant {
            authorization: Some(any_of(&GenericAuthorization {
                msg: MsgSend::type_url(),
            })),
            expiration: until.map(|seconds| Timestamp { seconds, nanos: 0 }),
        }),
    })
}

/// `bob`'s `MsgExec` of `messages`.
fn exec_by_bob(messages: Vec<Any>) -> TxMessage {
    TxMessage::of(&MsgExec {
        grantee: address("bob"),
        msgs: messages,
    })
}

/// `alice`'s fee allowance to `deploy` of `spend_limit` uakt until `until`, for the types
/// `allowed`.
fn allowance(spend_limit: u128, until: Option<UnixTime>, allowed: &[String]) -> TxMessage {
    let basic = BasicAllowance {
        spend_limit: vec![uakt(spend_limit)],
        expiration: until.map(|until| Timestamp {
            seconds: until.seconds,
            nanos: i32::try_from(until.nanoseconds).unwrap(),
        }),
    };

    TxMessage::of(&MsgGrantAllowance {
        granter: address("alice"),
        grantee: address("deploy"),
        allowance: Some(any_of(&AllowedMsgAllowance {
            allowance: Some(any_of(&basic)),
            allowed_messages: allowed.to_vec(),
        })),
    })
}

/// The grants `bob` holds, by the module's query.
async fn grants_of_bob(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
) -> Vec<GrantAuthorization> {
    let (ports, _life) = ports_naming(world, signer, &[]);

    ports
        .chain
        .reading()
        .query(
            GRANTEE_GRANTS,
            &QueryGranteeGrantsRequest {
                grantee: address("bob"),
                pagination: None,
            },
        )
        .await
        .unwrap()
        .grants
}

/// `x/authz` as the SDK's: a `MsgExec` without a grant is `authorization not found`; a grant
/// lets the grantee run the granter's message, and a second grant overwrites the first; a grant
/// whose expiration is not after the block's time is refused; once a block's time passes a
/// grant's expiration, its `BeginBlocker` drops it, so a simulation and a later block say
/// `authorization not found`, never `authorization expired`; a revoked grant is gone, and a
/// second revocation finds none.
#[scenario]
async fn authz_runs_a_granter_s_message_under_a_grant_until_it_expires_or_is_revoked() {
    let (world, signer) = grant_world();
    let send = || send_one("alice", "bob");

    let (_, code, log) = refusal(by(&world, &signer, "bob", vec![exec_by_bob(vec![send()])]).await);
    assert_eq!(code, 6);
    assert!(log.contains("authorization not found"), "{log}");

    by(
        &world,
        &signer,
        "alice",
        vec![grant_of_send("bob", Some(START_SECONDS + 100))],
    )
    .await
    .unwrap();
    by(&world, &signer, "alice", vec![grant_of_send("bob", None)])
        .await
        .unwrap();
    let grants = grants_of_bob(&world, &signer).await;
    assert_eq!(grants.len(), 1);
    assert_eq!(
        grants[0].expiration, None,
        "the second grant overwrote the first"
    );
    let alice_before = world
        .node
        .account(&substitute_public_key("alice").address())
        .unwrap();
    by(&world, &signer, "bob", vec![exec_by_bob(vec![send()])])
        .await
        .unwrap();
    let alice_after = world
        .node
        .account(&substitute_public_key("alice").address())
        .unwrap();
    assert_eq!(alice_after.balances[0].1, alice_before.balances[0].1 - 1);
    assert_eq!(
        alice_after.sequence, alice_before.sequence,
        "alice signed nothing"
    );

    let (codespace, code, log) = refusal(
        by(
            &world,
            &signer,
            "alice",
            vec![grant_of_send("bob", Some(START_SECONDS))],
        )
        .await,
    );
    assert_eq!(code, 6, "{codespace}");
    assert!(
        log.contains("expiration time of authorization should be more than current time"),
        "{log}"
    );

    by(
        &world,
        &signer,
        "alice",
        vec![grant_of_send("bob", Some(START_SECONDS + 100))],
    )
    .await
    .unwrap();
    world.node.commit_block_at(UnixTime {
        seconds: START_SECONDS + 200,
        nanoseconds: 0,
    });
    assert!(grants_of_bob(&world, &signer).await.is_empty());
    let (_, _, log) = refusal(by(&world, &signer, "bob", vec![exec_by_bob(vec![send()])]).await);
    assert!(log.contains("authorization not found"), "{log}");
    let (ports, _life) = ports_naming(&world, &signer, &["bob"]);
    let shown = ports.chain.reading().estimate_of_gas(200_000).unwrap();
    let in_the_block = ports
        .chain
        .submit(
            &[KeyLabel::parse("bob").unwrap()],
            vec![exec_by_bob(vec![send()])],
            &shown,
        )
        .await;
    let (codespace, code, log) = refusal(in_the_block);
    assert_eq!((codespace.as_str(), code), ("authz", 2), "{log}");

    by(&world, &signer, "alice", vec![grant_of_send("bob", None)])
        .await
        .unwrap();
    let revoke = || {
        TxMessage::of(&MsgRevoke {
            granter: address("alice"),
            grantee: address("bob"),
            msg_type_url: MsgSend::type_url(),
        })
    };
    by(&world, &signer, "alice", vec![revoke()]).await.unwrap();
    assert!(grants_of_bob(&world, &signer).await.is_empty());
    let (_, _, log) = refusal(by(&world, &signer, "alice", vec![revoke()]).await);
    assert!(log.contains("authorization not found"), "{log}");
}

/// `x/feegrant` as the SDK's: a second allowance of one granter to one grantee is refused; the
/// allowance pays a delegated key's fee and is removed once its spend limit is used up, after
/// which the fee grant is `not found`; an allowance for other types than `MsgExec` is `message
/// not allowed`. An allowance that expires between the last block and the next passes the
/// simulation and `check_tx`, at the last block's time, and is `fee allowance expired` in the
/// next block, whose `EndBlocker` then drops it; one that expired before the last block is gone,
/// so a simulation says `fee-grant not found`.
#[scenario]
async fn feegrant_pays_through_an_allowance_until_it_is_used_up_or_expires() {
    let (world, signer) = grant_world();
    let exec = [MsgExec::type_url()];
    by(
        &world,
        &signer,
        "alice",
        vec![grant_of_send("deploy", None)],
    )
    .await
    .unwrap();
    let alice_sends = || {
        TxMessage::of(&MsgSend {
            from_address: address("alice"),
            to_address: address("bob"),
            amount: vec![uakt(1)],
        })
    };
    let deploy = || by(&world, &signer, "deploy", vec![alice_sends()]);

    // The delegated transaction's fee at the localnet's price and adjustment: 2 messages,
    // 140000 gas, 210000 wanted, 5250 uakt.
    by(
        &world,
        &signer,
        "alice",
        vec![allowance(5_250, None, &exec)],
    )
    .await
    .unwrap();
    let (_, _, log) = refusal(by(&world, &signer, "alice", vec![allowance(1, None, &exec)]).await);
    assert!(log.contains("fee allowance already exists"), "{log}");
    let submitted = deploy().await.unwrap();
    assert_eq!(submitted.fee.amount.as_str(), "5250");
    let (_, code, log) = refusal(deploy().await);
    assert_eq!(code, 6);
    assert!(
        log.contains(&format!(
            "{} does not allow to pay fees for {}: fee-grant not found: not found",
            address("alice"),
            address("deploy")
        )),
        "{log}"
    );

    by(
        &world,
        &signer,
        "alice",
        vec![allowance(1_000_000, None, &[MsgSend::type_url()])],
    )
    .await
    .unwrap();
    let (_, _, log) = refusal(deploy().await);
    assert!(
        log.contains("message does not exist in allowed messages: message not allowed"),
        "{log}"
    );

    by(
        &world,
        &signer,
        "alice",
        vec![TxMessage::of(&MsgRevokeAllowance {
            granter: address("alice"),
            grantee: address("deploy"),
        })],
    )
    .await
    .unwrap();
    by(
        &world,
        &signer,
        "alice",
        vec![allowance(
            1_000_000,
            Some(between_the_next_two_blocks(&world)),
            &exec,
        )],
    )
    .await
    .unwrap();
    let in_the_block = deploy().await.unwrap_err();
    let Some(ChainError::RefusedInBlock { .. }) = Some(&in_the_block) else {
        panic!("the simulation or check_tx refused: {in_the_block:?}");
    };
    let (codespace, code, log) = refusal(Err(in_the_block));
    assert_eq!((codespace.as_str(), code), ("feegrant", 3), "{log}");
    assert!(
        log.contains("basic allowance: fee allowance expired"),
        "{log}"
    );
    let (_, _, log) = refusal(deploy().await);
    assert!(log.contains("fee-grant not found: not found"), "{log}");

    by(
        &world,
        &signer,
        "alice",
        vec![allowance(1_000_000, Some(time_after(&world, 100)), &exec)],
    )
    .await
    .unwrap();
    world.node.commit_block_at(time_after(&world, 200));
    let (_, _, log) = refusal(deploy().await);
    assert!(log.contains("fee-grant not found: not found"), "{log}");
}

/// `seconds` after the node's last block.
fn time_after(world: &ExampleWorld, seconds: i64) -> UnixTime {
    let last = world.node.block_time();

    UnixTime {
        seconds: last.seconds + seconds,
        ..last
    }
}

/// A time between the block of the next transaction and the block of the one after it: one and
/// a half block intervals after the node's last block.
fn between_the_next_two_blocks(world: &ExampleWorld) -> UnixTime {
    let last = world.node.block_time();
    let nanoseconds = i64::from(last.nanoseconds) + BLOCK_INTERVAL_SECONDS * 1_500_000_000;

    UnixTime {
        seconds: last.seconds + nanoseconds / 1_000_000_000,
        nanoseconds: u32::try_from(nanoseconds % 1_000_000_000).unwrap(),
    }
}

/// `x/feegrant` v0.2.0 revokes an allowance without the key of its expiration: `revokeAllowance`
/// deletes the queue's key of the pair the other way round. An allowance granted after the
/// revocation of one with an expiration, without an expiration itself, pays until the end of the
/// first block whose time is after the revoked one's expiration, whose `EndBlocker` removes it;
/// the fee grant is then `not found`.
#[scenario]
async fn a_revoked_allowance_s_expiration_removes_the_allowance_granted_after_it() {
    let (world, signer) = grant_world();
    let exec = [MsgExec::type_url()];
    by(
        &world,
        &signer,
        "alice",
        vec![grant_of_send("deploy", None)],
    )
    .await
    .unwrap();
    let revoked_until = time_after(&world, 100);
    by(
        &world,
        &signer,
        "alice",
        vec![allowance(1_000_000, Some(revoked_until), &exec)],
    )
    .await
    .unwrap();
    by(
        &world,
        &signer,
        "alice",
        vec![TxMessage::of(&MsgRevokeAllowance {
            granter: address("alice"),
            grantee: address("deploy"),
        })],
    )
    .await
    .unwrap();
    by(
        &world,
        &signer,
        "alice",
        vec![allowance(1_000_000, None, &exec)],
    )
    .await
    .unwrap();
    let alice_sends = || {
        TxMessage::of(&MsgSend {
            from_address: address("alice"),
            to_address: address("bob"),
            amount: vec![uakt(1)],
        })
    };
    by(&world, &signer, "deploy", vec![alice_sends()])
        .await
        .unwrap();

    // A block at the revoked allowance's expiration leaves its key: the queue ends before it.
    // The transaction's block, after it, pays the fee, and its `EndBlocker` takes the key.
    world.node.commit_block_at(revoked_until);
    by(&world, &signer, "deploy", vec![alice_sends()])
        .await
        .unwrap();

    let (ports, _life) = ports_naming(&world, &signer, &[]);
    let asked = ports
        .chain
        .reading()
        .query(
            ALLOWANCE,
            &QueryAllowanceRequest {
                granter: address("alice"),
                grantee: address("deploy"),
            },
        )
        .await;
    let (codespace, code, log) = match asked {
        Err(ChainError::Refused(refusal)) => (refusal.codespace, refusal.code, refusal.log),
        other => panic!("the allowance is still there: {other:?}"),
    };
    assert_eq!((codespace.as_str(), code), ("sdk", 6));
    assert_eq!(
        log,
        "rpc error: code = Internal desc = fee-grant not found: not found: unknown request"
    );
    let (_, _, log) = refusal(by(&world, &signer, "deploy", vec![alice_sends()]).await);
    assert!(log.contains("fee-grant not found: not found"), "{log}");
}

/// A message `authz` never executes (aura-spec ID-67) inside a `MsgExec`, at any depth, is
/// refused by the ante handler: in a simulation and at `check_tx`, with the SDK's
/// `unauthorized`.
#[scenario]
async fn a_message_of_id_67_inside_msg_exec_is_refused_by_the_ante_handler() {
    let (world, signer) = grant_world();
    let encryption_key = Any {
        type_url: OUTSIDE_AUTHZ[0].to_owned(),
        value: Default::default(),
    };
    let nested = any_of(&MsgExec {
        grantee: address("bob"),
        msgs: vec![encryption_key],
    });

    let (codespace, code, log) = refusal(
        by(
            &world,
            &signer,
            "bob",
            vec![exec_by_bob(vec![nested.clone()])],
        )
        .await,
    );
    assert_eq!((codespace.as_str(), code), ("sdk", 6));
    assert!(
        log.contains(
            "found disabled msg type: /aura.identity.v1.MsgSetEncryptionKey: unauthorized"
        ),
        "{log}"
    );

    let (ports, _life) = ports_naming(&world, &signer, &["bob"]);
    let shown = ports.chain.reading().estimate_of_gas(200_000).unwrap();
    let checked = ports
        .chain
        .submit(
            &[KeyLabel::parse("bob").unwrap()],
            vec![exec_by_bob(vec![nested])],
            &shown,
        )
        .await;
    let Err(ChainError::Refused(refused)) = checked else {
        panic!("check_tx took it: {checked:?}");
    };
    assert_eq!((refused.codespace.as_str(), refused.code), ("sdk", 4));
}
