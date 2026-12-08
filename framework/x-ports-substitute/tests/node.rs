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
use x_ports::network::HttpAnswer;
use x_ports::signer::{Approval, Signer as _};
use x_ports_substitute::chain_node::{
    GAS_OF_THE_ANTE_HANDLER, GAS_OF_THE_FEE_DEDUCTION, NodeAccount,
};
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
                public_key,
                sign_doc: sign_doc.clone(),
            })
            .await
            .unwrap()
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
