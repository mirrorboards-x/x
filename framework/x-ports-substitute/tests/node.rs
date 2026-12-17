//! The substitute node answers as the chain does where `x` sees it (x-spec, "Porty zastępcze"):
//! the ante handler in the SDK's order, which writes nothing when it fails; a `MsgSend` its
//! sender does not sign refused by the ante handler, never in the block; a simulation without a
//! fee that uses less gas than the block; a transaction past its gas limit refused in the block
//! with the SDK's `out of gas`, its fee kept, the ante handler's events in its result and its
//! messages undone, unless its ante handler itself runs out of gas, which writes nothing; the
//! public keys of every signer checked before any sequence; and a deleted identity that refuses
//! an acceptance with the module's `identity deleted`. Natively and as WASM:
//! `bin/test-scenarios.sh framework/x-ports-substitute node`.

use aura_chain_sdk::aura::budget::v1::{Subject, SubjectKind};
use aura_chain_sdk::aura::deployment::v1beta4::MsgCloseDeployment;
use aura_chain_sdk::aura::identity::v1::{
    DelegationKind, HostingExecAuthorization, KeyRole, MsgAcceptKey, MsgCreateIdentity,
    MsgHostingExec, MsgOfferKey, MsgRevokeDelegation, MsgSetEncryptionKey, TransferMode,
};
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
use std::cell::Cell;
use std::rc::Rc;

use aura_chain_sdk::cosmos::authz::v1beta1::{
    GenericAuthorization, Grant, GrantAuthorization, MsgExec, MsgGrant, MsgRevoke,
    QueryGranteeGrantsRequest,
};
use aura_chain_sdk::cosmos::feegrant::v1beta1::{
    AllowedMsgAllowance, BasicAllowance, MsgGrantAllowance, MsgRevokeAllowance, PeriodicAllowance,
    QueryAllowanceRequest,
};
use pbjson_types::{Duration, Timestamp};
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
    BLOCK_INTERVAL_SECONDS, Fault, FaultCall, GAS_OF_THE_ANTE_HANDLER, GAS_OF_THE_FEE_DEDUCTION,
    NodeAccount, UNREADABLE_ANSWER, UNSHOWABLE_HEIGHT,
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
        tls_roots: None,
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
    world
        .aura
        .offer_control_key("delta-team", &bob, TransferMode::Rotate, None, None);
    world.aura.delete_identity("delta-team");
    let accept = any_of(&MsgAcceptKey {
        key: bob.to_string(),
        name: "delta-team".to_owned(),
        role: KeyRole::Control as i32,
        transfer_mode: TransferMode::Rotate as i32,
        ..Default::default()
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

/// The decorator of ID-67 reads `kind` of a `MsgRevokeDelegation` (outside `authz` for `SERVICE`
/// and `CI`), and descends into `MsgHostingExec` (ID-74) as into `MsgExec`; a carrier it cannot
/// read is refused.
#[scenario]
async fn the_decorator_of_id_67_reads_the_kind_and_descends_into_a_hosting_exec() {
    let (world, signer) = grant_world();
    let revoke = |kind: DelegationKind| {
        any_of(&MsgRevokeDelegation {
            signer: address("alice"),
            key: vec![1; 33].into(),
            kind: kind as i32,
        })
    };
    let exec_of = |inner: Any| {
        exec_by_bob(vec![any_of(&MsgExec {
            grantee: address("bob"),
            msgs: vec![inner],
        })])
    };
    let hosting = |inner: Vec<Any>| {
        any_of(&MsgHostingExec {
            signer: address("alice"),
            identity_id: 1,
            msgs: inner,
        })
    };
    let disabled = |log: &str| {
        log.contains("must be signed by its key, not sent inside another message (ID-67)")
    };

    for kind in [DelegationKind::Service, DelegationKind::Ci] {
        let (codespace, code, log) =
            refusal(by(&world, &signer, "bob", vec![exec_of(revoke(kind))]).await);
        assert_eq!((codespace.as_str(), code), ("sdk", 6), "{kind:?}");
        assert!(disabled(&log), "{kind:?}: {log}");
    }
    for kind in [DelegationKind::Job, DelegationKind::Client] {
        let (_, _, log) = refusal(by(&world, &signer, "bob", vec![exec_of(revoke(kind))]).await);
        assert!(!disabled(&log), "{kind:?} passes the decorator: {log}");
    }
    let encryption_key = any_of(&MsgSetEncryptionKey {
        signer: address("alice"),
        ..Default::default()
    });
    let (_, _, log) = refusal(
        by(
            &world,
            &signer,
            "bob",
            vec![exec_of(hosting(vec![encryption_key]))],
        )
        .await,
    );
    assert!(disabled(&log), "inside a MsgHostingExec: {log}");
    // A simulation answers every refusal as the SDK's `unknown request`; the log keeps the error.
    let (_, _, log) = refusal(
        by(
            &world,
            &signer,
            "bob",
            vec![exec_of(Any {
                type_url: MsgHostingExec::type_url(),
                value: vec![0xff].into(),
            })],
        )
        .await,
    );
    assert!(
        log.contains("tx parse error") && !disabled(&log),
        "a nested carrier that cannot be read is a transaction that does not decode: {log}"
    );
}

/// ID-68: an acceptance of a control key repeats the transfer mode of the offer, and the chain
/// refuses one with another mode with `no key offer` (`ErrNoKeyOffer`).
#[scenario]
async fn an_acceptance_that_does_not_repeat_the_offer_s_transfer_mode_is_no_key_offer() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    let control = substitute_public_key("delta-control").address();
    world.aura.add_identity("delta-team", &control, &control);
    world
        .aura
        .offer_control_key("delta-team", &bob, TransferMode::Rotate, None, None);
    let accept = any_of(&MsgAcceptKey {
        key: bob.to_string(),
        name: "delta-team".to_owned(),
        role: KeyRole::Control as i32,
        transfer_mode: TransferMode::Whole as i32,
        ..Default::default()
    });

    let checked = broadcast(
        &world,
        &tx_bytes(&bobs("3750", 150_000), vec![accept], true).await,
    );
    let result = tx_result(&world, &checked);

    assert_eq!(
        (result["codespace"].clone(), result["code"].clone()),
        (json!("identity"), json!(13))
    );
    assert!(
        result["log"]
            .as_str()
            .unwrap()
            .contains("transfer mode TRANSFER_MODE_ROTATE"),
        "{result}"
    );
}

/// What the node answers `message`, signed by `bob` at his next sequence: the `(codespace, code)`
/// of the check when it refuses, else of the block, `("", 0)` when it took it.
async fn outcome(world: &ExampleWorld, sequence: &Cell<u64>, message: Any) -> (String, i64) {
    let tx = TxOf {
        sequence: sequence.get(),
        ..bobs("3750", 150_000)
    };
    let checked = broadcast(world, &tx_bytes(&tx, vec![message], true).await);
    let code_of = |answer: &Value| {
        (
            answer["codespace"].as_str().unwrap_or_default().to_owned(),
            answer["code"].as_i64().unwrap_or_default(),
        )
    };
    if code_of(&checked).1 != 0 {
        return code_of(&checked);
    }
    sequence.set(sequence.get() + 1);

    code_of(&tx_result(world, &checked))
}

/// The price Go writes for none: present, with no denomination and the amount `0`.
fn empty_price() -> Option<Coin> {
    Some(Coin {
        denom: String::new(),
        amount: "0".to_owned(),
    })
}

fn price(amount: &str) -> Option<Coin> {
    Some(Coin {
        denom: "uakt".to_owned(),
        amount: amount.to_owned(),
    })
}

/// ID-68, ID-81: `MsgOfferKey` is checked in the spec's order, role, mode, price, refund address,
/// each with its own error of the identity module: 24 `invalid transfer mode`, 29 `invalid
/// transfer terms`, 28 `invalid refund address`. A shape the chain accepts, `WHOLE` and `IDENTITY`
/// offers too, passes.
#[scenario]
async fn an_offer_is_checked_in_the_order_role_mode_price_refund_address() {
    let world = ExampleWorld::new();
    let sequence = Cell::new(0);
    let bob = substitute_public_key("bob").address();
    let carol = substitute_public_key("carol").address();
    let id = world.aura.add_identity("delta-team", &bob, &bob);
    let refund = carol.to_string();
    let uatom = Some(Coin {
        denom: "uatom".to_owned(),
        amount: "1".to_owned(),
    });
    use KeyRole::{Active, Control};
    use TransferMode::{Identity, Rotate, Unspecified, Whole};
    // (role, mode, price, refund address, the code the check answers, 0 for none)
    let cases = [
        (Control, Unspecified as i32, None, "", 24),
        (Active, Rotate as i32, None, "", 24),
        // A mode the enumeration does not have is invalid in both roles, the active one even
        // when the generated type would read it as UNSPECIFIED.
        (Active, 7, None, "", 24),
        (Control, 7, None, "", 24),
        (Control, Unspecified as i32, price("1"), refund.as_str(), 24),
        (Control, Rotate as i32, price("0"), refund.as_str(), 29),
        (Active, Unspecified as i32, price("0"), refund.as_str(), 29),
        (Control, Whole as i32, uatom, refund.as_str(), 29),
        (Control, Whole as i32, price("x"), refund.as_str(), 29),
        (Control, Rotate as i32, None, refund.as_str(), 28),
        (Active, Unspecified as i32, None, refund.as_str(), 28),
        (Control, Whole as i32, price("5"), "", 28),
        (Control, Identity as i32, None, "", 28),
        (Control, Whole as i32, price("5"), "not-an-address", 28),
        (Control, Whole as i32, price("5"), refund.as_str(), 0),
        (Control, Whole as i32, price("0"), "", 0),
        (Control, Identity as i32, price("0"), refund.as_str(), 0),
        (Control, Rotate as i32, None, "", 0),
        // The price Go writes, present and empty (`nullable = false`): denom "" and amount "0".
        (Control, Rotate as i32, empty_price(), "", 0),
        (Control, Rotate as i32, Some(Coin::default()), "", 0),
        (Control, Whole as i32, empty_price(), "", 0),
    ];

    for (role, mode, price, refund_address, code) in cases {
        let offer = any_of(&MsgOfferKey {
            signer: bob.to_string(),
            identity_id: id,
            role: role as i32,
            key: carol.to_string(),
            transfer_mode: mode,
            refund_address: refund_address.to_owned(),
            price: price.clone(),
        });

        let (codespace, answered) = outcome(&world, &sequence, offer).await;

        let said = format!("{role:?} {mode} {price:?} {refund_address:?}");
        if code == 0 {
            assert_eq!((codespace.as_str(), answered), ("", 0), "{said}");
        } else {
            assert_eq!((codespace.as_str(), answered), ("identity", code), "{said}");
        }
    }
}

/// ID-68, ID-81: the shape of `MsgAcceptKey` is that of `MsgOfferKey`, and `expected_balance` and
/// `expected_funds` are for the control role in the `WHOLE` mode only (29); an acceptance of the
/// right shape that differs from the offer in its mode, refund address or price is `no key offer`
/// (13), the price compared by value. A `WHOLE` acceptance pays the price to the refund address,
/// clears the active key and takes the control role.
#[scenario]
async fn an_acceptance_has_the_shape_of_an_offer_and_is_compared_with_it() {
    use TransferMode::{Rotate, Unspecified, Whole};
    let world = ExampleWorld::new();
    let sequence = Cell::new(0);
    let bob = substitute_public_key("bob").address();
    let alice = substitute_public_key("alice").address();
    let carol = substitute_public_key("carol").address();
    let control = substitute_public_key("delta-control").address();
    world.aura.add_identity("delta-team", &control, &control);
    let accept = |mode: TransferMode, refund: &str, price: Option<Coin>, expected: Vec<Coin>| {
        any_of(&MsgAcceptKey {
            key: bob.to_string(),
            name: "delta-team".to_owned(),
            role: KeyRole::Control as i32,
            transfer_mode: mode as i32,
            refund_address: refund.to_owned(),
            price,
            expected_balance: expected,
            expected_funds: Vec::new(),
        })
    };
    let one = |denom: &str| Coin {
        denom: denom.to_owned(),
        amount: "1".to_owned(),
    };
    let nine: Vec<Coin> = (0..9).map(|n| one(&format!("d{n}"))).collect();
    let alice_text = alice.to_string();
    let carol_text = carol.to_string();

    world
        .aura
        .offer_control_key("delta-team", &bob, Rotate, None, None);
    let shapes = [
        (accept(Unspecified, "", price("1"), vec![one("uakt")]), 24),
        (accept(Rotate, "", price("1"), vec![one("uakt")]), 29),
        (accept(Rotate, &alice_text, None, vec![one("uakt")]), 28),
        (accept(Rotate, "", None, vec![one("uakt")]), 29),
        (accept(Whole, &alice_text, price("5"), nine), 29),
    ];
    for (message, code) in shapes {
        let (codespace, answered) = outcome(&world, &sequence, message).await;
        assert_eq!((codespace.as_str(), answered), ("identity", code));
    }

    // The comparison with the offer: ROTATE offered, WHOLE accepted.
    let (codespace, answered) = outcome(&world, &sequence, accept(Whole, "", None, vec![])).await;
    assert_eq!((codespace.as_str(), answered), ("identity", 13));
    world
        .aura
        .offer_control_key("delta-team", &bob, Whole, Some(&alice), price("5"));
    for message in [
        accept(Whole, &alice_text, price("6"), vec![]),
        accept(Whole, &carol_text, price("5"), vec![]),
        accept(Whole, &alice_text, None, vec![]),
        accept(Rotate, "", None, vec![]),
    ] {
        let (codespace, answered) = outcome(&world, &sequence, message).await;
        assert_eq!((codespace.as_str(), answered), ("identity", 13));
    }

    let alice_before = world.node.account(&alice).unwrap().balances;
    // The conditions of `WHOLE` (ID-81) are not simulated; the shape takes them.
    let accepted = accept(Whole, &alice_text, price("5"), vec![one("uakt")]);
    assert_eq!(
        outcome(&world, &sequence, accepted).await,
        (String::new(), 0)
    );
    let taken = world.aura.identity("delta-team").unwrap();
    assert_eq!(taken.control_key, bob.to_string());
    assert_eq!(
        taken.active_key, "",
        "ID-70: the active key goes with a WHOLE transfer"
    );
    let alice_after = world.node.account(&alice).unwrap().balances;
    let uakt_of = |balances: &[(String, u128)]| {
        balances
            .iter()
            .find(|(denom, _)| denom == "uakt")
            .unwrap()
            .1
    };
    assert_eq!(
        uakt_of(&alice_after),
        uakt_of(&alice_before) + 5,
        "the price is paid"
    );
}

/// An acceptance with a price Go writes, present and empty, is of an offer with no price, in both
/// forms: denom "" with amount "0", and the default coin.
#[scenario]
async fn an_empty_price_that_is_present_matches_an_offer_with_no_price() {
    let world = ExampleWorld::new();
    let sequence = Cell::new(0);
    let bob = substitute_public_key("bob").address();
    let control = substitute_public_key("delta-control").address();
    for (name, empty) in [
        ("delta-team", empty_price()),
        ("gamma-team", Some(Coin::default())),
    ] {
        world.aura.add_identity(name, &control, &control);
        world
            .aura
            .offer_control_key(name, &bob, TransferMode::Rotate, None, None);
        let accept = any_of(&MsgAcceptKey {
            key: bob.to_string(),
            name: name.to_owned(),
            role: KeyRole::Control as i32,
            transfer_mode: TransferMode::Rotate as i32,
            price: empty,
            ..Default::default()
        });

        assert_eq!(outcome(&world, &sequence, accept).await, (String::new(), 0));
        assert_eq!(
            world.aura.identity(name).unwrap().control_key,
            bob.to_string()
        );
    }
}

/// A `WHOLE` acceptance at the price 0 pays nothing, so it creates no account and no zero
/// balance, with a refund address and without one (ID-81).
#[scenario]
async fn a_whole_acceptance_at_the_price_zero_creates_no_account() {
    let world = ExampleWorld::new();
    let sequence = Cell::new(0);
    let bob = substitute_public_key("bob").address();
    let carol = substitute_public_key("carol").address();
    let control = substitute_public_key("delta-control").address();
    for (name, refund) in [("delta-team", None), ("gamma-team", Some(&carol))] {
        world.aura.add_identity(name, &control, &control);
        world
            .aura
            .offer_control_key(name, &bob, TransferMode::Whole, refund, price("0"));
        let accept = any_of(&MsgAcceptKey {
            key: bob.to_string(),
            name: name.to_owned(),
            role: KeyRole::Control as i32,
            transfer_mode: TransferMode::Whole as i32,
            refund_address: refund.map(ToString::to_string).unwrap_or_default(),
            price: price("0"),
            ..Default::default()
        });

        assert_eq!(outcome(&world, &sequence, accept).await, (String::new(), 0));
        assert_eq!(
            world.aura.identity(name).unwrap().control_key,
            bob.to_string()
        );
    }
    assert!(
        world.node.account(&carol).is_none(),
        "no account for a price of 0"
    );
}

/// The time of a node's block as the chain's `Timestamp` holds it.
fn timestamp_of(time: UnixTime) -> Timestamp {
    Timestamp {
        seconds: time.seconds,
        nanos: i32::try_from(time.nanoseconds).unwrap(),
    }
}

/// The acceptance of the control key `bob` of the identity `name` in `mode`, with no price.
fn control_acceptance(name: &str, mode: TransferMode) -> Any {
    let bob = substitute_public_key("bob").address();

    any_of(&MsgAcceptKey {
        key: bob.to_string(),
        name: name.to_owned(),
        role: KeyRole::Control as i32,
        transfer_mode: mode as i32,
        price: if mode == TransferMode::Whole {
            price("0")
        } else {
            None
        },
        ..Default::default()
    })
}

/// ID-68: an identity that no control key has taken over has no `taken_over_at`.
#[scenario]
async fn an_identity_no_control_key_took_over_has_no_taken_over_at() {
    let world = ExampleWorld::new();
    let control = substitute_public_key("delta-control").address();
    world.aura.add_identity("delta-team", &control, &control);

    assert_eq!(
        world.aura.identity("delta-team").unwrap().taken_over_at,
        None
    );
}

/// ID-68: the acceptance of a control key in the mode `WHOLE` writes the time of its block to
/// `taken_over_at` of the identity.
#[scenario]
async fn a_whole_acceptance_sets_taken_over_at_to_the_block_time() {
    let world = ExampleWorld::new();
    let sequence = Cell::new(0);
    let bob = substitute_public_key("bob").address();
    let control = substitute_public_key("delta-control").address();
    world.aura.add_identity("delta-team", &control, &control);
    world
        .aura
        .offer_control_key("delta-team", &bob, TransferMode::Whole, None, price("0"));

    let accept = control_acceptance("delta-team", TransferMode::Whole);

    assert_eq!(outcome(&world, &sequence, accept).await, (String::new(), 0));
    assert_eq!(
        world.aura.identity("delta-team").unwrap().taken_over_at,
        Some(timestamp_of(world.node.block_time()))
    );
}

/// ID-68: a `ROTATE` acceptance leaves `taken_over_at` as it was, empty before any takeover and
/// the time of the last one after it.
#[scenario]
async fn a_rotate_acceptance_leaves_taken_over_at_as_it_was() {
    let world = ExampleWorld::new();
    let sequence = Cell::new(0);
    let bob = substitute_public_key("bob").address();
    let control = substitute_public_key("delta-control").address();
    world.aura.add_identity("delta-team", &control, &control);
    world
        .aura
        .offer_control_key("delta-team", &bob, TransferMode::Rotate, None, None);

    let rotate = control_acceptance("delta-team", TransferMode::Rotate);

    assert_eq!(outcome(&world, &sequence, rotate).await, (String::new(), 0));
    assert_eq!(
        world.aura.identity("delta-team").unwrap().taken_over_at,
        None
    );

    world
        .aura
        .offer_control_key("delta-team", &bob, TransferMode::Whole, None, price("0"));
    let whole = control_acceptance("delta-team", TransferMode::Whole);
    assert_eq!(outcome(&world, &sequence, whole).await, (String::new(), 0));
    let taken_over_at = timestamp_of(world.node.block_time());
    assert_eq!(
        world.aura.identity("delta-team").unwrap().taken_over_at,
        Some(taken_over_at)
    );

    world
        .aura
        .offer_control_key("delta-team", &bob, TransferMode::Rotate, None, None);
    let rotate = control_acceptance("delta-team", TransferMode::Rotate);
    assert_eq!(outcome(&world, &sequence, rotate).await, (String::new(), 0));
    assert_ne!(timestamp_of(world.node.block_time()), taken_over_at);
    assert_eq!(
        world.aura.identity("delta-team").unwrap().taken_over_at,
        Some(taken_over_at)
    );
}

/// ID-68: an active key's acceptance is no takeover, and an identity in a space has no
/// `taken_over_at` even when its organization is taken over.
#[scenario]
async fn an_identity_in_a_space_keeps_taken_over_at_empty() {
    let world = ExampleWorld::new();
    let sequence = Cell::new(0);
    let bob = substitute_public_key("bob").address();
    let carol = substitute_public_key("carol").address();
    let control = substitute_public_key("delta-control").address();
    world.aura.add_identity("delta-team", &control, &control);
    world
        .aura
        .add_owned_identity("delta-team/ci", "delta-team", &carol);
    world.aura.offer_active_key("delta-team", &bob);
    let active = any_of(&MsgAcceptKey {
        key: bob.to_string(),
        name: "delta-team".to_owned(),
        role: KeyRole::Active as i32,
        transfer_mode: TransferMode::Unspecified as i32,
        ..Default::default()
    });

    assert_eq!(outcome(&world, &sequence, active).await, (String::new(), 0));
    assert_eq!(
        world.aura.identity("delta-team").unwrap().taken_over_at,
        None
    );

    world
        .aura
        .offer_control_key("delta-team", &bob, TransferMode::Whole, None, price("0"));
    let whole = control_acceptance("delta-team", TransferMode::Whole);
    assert_eq!(outcome(&world, &sequence, whole).await, (String::new(), 0));
    assert!(
        world
            .aura
            .identity("delta-team")
            .unwrap()
            .taken_over_at
            .is_some()
    );
    assert_eq!(
        world.aura.identity("delta-team/ci").unwrap().taken_over_at,
        None
    );
}

/// ID-68: an identity that `MsgCreateIdentity` made has no `taken_over_at`, as a creation is no
/// takeover.
#[scenario]
async fn a_created_identity_has_no_taken_over_at() {
    let world = ExampleWorld::new();
    let sequence = Cell::new(0);
    let bob = substitute_public_key("bob").address();
    let create = any_of(&MsgCreateIdentity {
        control_key: bob.to_string(),
        name: "beta-team".to_owned(),
        active_key: bob.to_string(),
    });

    assert_eq!(outcome(&world, &sequence, create).await, (String::new(), 0));
    assert_eq!(
        world.aura.identity("beta-team").unwrap().taken_over_at,
        None
    );
}

/// ID-68: `taken_over_at` is the time of the LAST takeover: a second `WHOLE` acceptance, in a
/// later block, replaces the time of the first.
#[scenario]
async fn a_second_whole_acceptance_replaces_taken_over_at() {
    let world = ExampleWorld::new();
    let sequence = Cell::new(0);
    let bob = substitute_public_key("bob").address();
    let control = substitute_public_key("delta-control").address();
    world.aura.add_identity("delta-team", &control, &control);
    let mut times = Vec::new();
    for _ in 0..2 {
        world
            .aura
            .offer_control_key("delta-team", &bob, TransferMode::Whole, None, price("0"));
        let whole = control_acceptance("delta-team", TransferMode::Whole);
        assert_eq!(outcome(&world, &sequence, whole).await, (String::new(), 0));
        times.push(timestamp_of(world.node.block_time()));
    }

    assert_ne!(times[0], times[1]);
    assert_eq!(
        world.aura.identity("delta-team").unwrap().taken_over_at,
        Some(times[1])
    );
}

/// ID-68: `taken_over_at` keeps the nanoseconds of the block's time.
#[scenario]
async fn taken_over_at_keeps_the_nanoseconds_of_the_block_time() {
    let world = ExampleWorld::new();
    let sequence = Cell::new(0);
    let bob = substitute_public_key("bob").address();
    let control = substitute_public_key("delta-control").address();
    world.aura.add_identity("delta-team", &control, &control);
    world
        .aura
        .offer_control_key("delta-team", &bob, TransferMode::Whole, None, price("0"));
    let last = world.node.block_time();
    world.node.commit_block_at(UnixTime {
        seconds: last.seconds + 100,
        nanoseconds: 123_456_789,
    });
    let whole = control_acceptance("delta-team", TransferMode::Whole);

    assert_eq!(outcome(&world, &sequence, whole).await, (String::new(), 0));
    assert_eq!(world.node.block_time().nanoseconds, 123_456_789);
    assert_eq!(
        world.aura.identity("delta-team").unwrap().taken_over_at,
        Some(timestamp_of(world.node.block_time()))
    );
    assert_eq!(
        world
            .aura
            .identity("delta-team")
            .unwrap()
            .taken_over_at
            .unwrap()
            .nanos,
        123_456_789
    );
}

/// ID-68: the keeper's `DeleteIdentity` keeps `taken_over_at`, so the tombstone of a taken-over
/// identity carries the time of its takeover.
#[scenario]
async fn a_tombstone_keeps_the_time_of_its_takeover() {
    let world = ExampleWorld::new();
    let sequence = Cell::new(0);
    let bob = substitute_public_key("bob").address();
    let control = substitute_public_key("delta-control").address();
    world.aura.add_identity("delta-team", &control, &control);
    world
        .aura
        .offer_control_key("delta-team", &bob, TransferMode::Whole, None, price("0"));
    let whole = control_acceptance("delta-team", TransferMode::Whole);
    assert_eq!(outcome(&world, &sequence, whole).await, (String::new(), 0));
    let taken_over = world.aura.identity("delta-team").unwrap();
    assert!(taken_over.taken_over_at.is_some());

    let delete = any_of(&aura_chain_sdk::aura::identity::v1::MsgDeleteIdentity {
        signer: bob.to_string(),
        identity_id: taken_over.id,
    });
    assert_eq!(outcome(&world, &sequence, delete).await, (String::new(), 0));

    let tombstone = world.aura.identity("delta-team").unwrap();
    assert_eq!(
        tombstone.status,
        aura_chain_sdk::aura::identity::v1::IdentityStatus::Deleted as i32
    );
    assert_eq!(tombstone.taken_over_at, taken_over.taken_over_at);
}

/// The `IDENTITY` acceptance is not simulated (the counter ID-69, the tombstones and certificates
/// ID-70 and the guards ID-71 are the chain's), so the node refuses it and changes nothing.
#[scenario]
async fn an_identity_acceptance_is_refused_as_not_simulated() {
    let world = ExampleWorld::new();
    let sequence = Cell::new(0);
    let bob = substitute_public_key("bob").address();
    let carol = substitute_public_key("carol").address();
    let control = substitute_public_key("delta-control").address();
    world.aura.add_identity("delta-team", &control, &control);
    world.aura.offer_control_key(
        "delta-team",
        &bob,
        TransferMode::Identity,
        Some(&carol),
        None,
    );
    let accept = any_of(&MsgAcceptKey {
        key: bob.to_string(),
        name: "delta-team".to_owned(),
        role: KeyRole::Control as i32,
        transfer_mode: TransferMode::Identity as i32,
        refund_address: carol.to_string(),
        ..Default::default()
    });

    let (codespace, answered) = outcome(&world, &sequence, accept).await;

    assert_eq!(codespace, "sdk");
    assert_ne!(answered, 0);
    let held = world.aura.identity("delta-team").unwrap();
    assert_eq!(held.control_key, control.to_string());
    assert_eq!(held.control_epoch, 1, "no counter was raised");
}

/// ID-68: the ROTATE offer has no refund address, so an acceptance that names one is refused at
/// the check, as `invalid refund address` (28), before it is compared with the offer.
#[scenario]
async fn an_acceptance_that_names_a_refund_address_the_offer_does_not_have_is_refused_at_the_check()
{
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    let control = substitute_public_key("delta-control").address();
    world.aura.add_identity("delta-team", &control, &control);
    world
        .aura
        .offer_control_key("delta-team", &bob, TransferMode::Rotate, None, None);
    let accept = any_of(&MsgAcceptKey {
        key: bob.to_string(),
        name: "delta-team".to_owned(),
        role: KeyRole::Control as i32,
        transfer_mode: TransferMode::Rotate as i32,
        refund_address: control.to_string(),
        ..Default::default()
    });

    let checked = broadcast(
        &world,
        &tx_bytes(&bobs("3750", 150_000), vec![accept], true).await,
    );

    assert_eq!(
        (checked["codespace"].clone(), checked["code"].clone()),
        (json!("identity"), json!(28))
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
            hosting_exec_messages: Vec::new(),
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
                    hosting_exec_messages: Vec::new(),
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

/// `alice`'s grant of `authorization` on `MsgHostingExec` to `bob`, until revoked.
fn hosting_exec_grant(authorization: &HostingExecAuthorization) -> TxMessage {
    TxMessage::of(&MsgGrant {
        granter: address("alice"),
        grantee: address("bob"),
        grant: Some(Grant {
            authorization: Some(any_of(authorization)),
            expiration: None,
        }),
    })
}

/// `bob`'s `MsgExec` of a `MsgHostingExec` of `alice`'s hosting account that executes `inner`.
fn hosting_exec_by_bob(inner: Vec<Any>) -> TxMessage {
    exec_by_bob(vec![any_of(&MsgHostingExec {
        signer: address("alice"),
        identity_id: 1,
        msgs: inner,
    })])
}

/// A `MsgSend` of 1 uakt from the hosting account of the identity `identity_id` to `bob`, a message
/// a `MsgHostingExec` of that identity executes (ID-74).
fn hosted_send(identity_id: u64) -> Any {
    any_of(&MsgSend {
        from_address: x_ports::chain::identity::hosting_account(identity_id).to_string(),
        to_address: address("bob"),
        amount: vec![uakt(1)],
    })
}

/// A `MsgCloseDeployment` of the hosting account of the identity `identity_id`.
fn hosted_close(identity_id: u64) -> Any {
    any_of(&MsgCloseDeployment {
        id: Some(aura_chain_sdk::aura::deployment::v1::DeploymentId {
            owner: x_ports::chain::identity::hosting_account(identity_id).to_string(),
            dseq: 1,
        }),
    })
}

/// A `MsgCloseGroup` of the hosting account of the identity `identity_id`, a message of the list
/// the substitute does not run.
fn hosted_close_group(identity_id: u64) -> Any {
    any_of(&aura_chain_sdk::aura::deployment::v1beta4::MsgCloseGroup {
        id: Some(aura_chain_sdk::aura::deployment::v1::GroupId {
            owner: x_ports::chain::identity::hosting_account(identity_id).to_string(),
            dseq: 1,
            gseq: 1,
        }),
    })
}

/// `HostingExecAuthorization` (ID-80) on the substitute's `x/authz`: a grant on `MsgHostingExec`
/// takes one only of its shape (1 to 32 types, each starting with `/`, none twice, a budget
/// subject that is empty or of a known kind with an identifier above 0, `ErrInvalidHostingMsg`),
/// records the list and the budget subject as given, and its `Accept` lets a `MsgExec` through
/// only when every inner message has a type of the list: any other is `ErrNotAllowed`, in the
/// simulation and in the block, and the grant stays.
#[scenario]
async fn a_hosting_exec_authorization_is_checked_recorded_and_enforced_on_exec() {
    let (world, signer) = grant_world();
    let listing = |types: &[String], subject: Option<Subject>| HostingExecAuthorization {
        msg_type_urls: types.to_vec(),
        budget_subject: subject,
    };
    let send = MsgSend::type_url();
    let close = MsgCloseDeployment::type_url();
    let identity_subject = Subject {
        kind: SubjectKind::Identity as i32,
        id: 7,
    };

    for (case, bad) in [
        ("no type", listing(&[], None)),
        (
            "a type that does not start with /",
            listing(&["MsgSend".to_owned()], None),
        ),
        ("a type twice", listing(&[send.clone(), send.clone()], None)),
        (
            "33 types",
            listing(
                &(0..33)
                    .map(|index| format!("/t.v1.Msg{index}"))
                    .collect::<Vec<_>>(),
                None,
            ),
        ),
        (
            "a subject of no known kind",
            listing(
                std::slice::from_ref(&send),
                Some(Subject { kind: 0, id: 7 }),
            ),
        ),
        (
            "a present empty subject (kind 0, id 0): the chain's validateBudgetSubject has none",
            listing(
                std::slice::from_ref(&send),
                Some(Subject { kind: 0, id: 0 }),
            ),
        ),
        (
            "a subject with the identifier 0",
            listing(
                std::slice::from_ref(&send),
                Some(Subject {
                    kind: SubjectKind::Service as i32,
                    id: 0,
                }),
            ),
        ),
    ] {
        // A simulation answers every refusal as the SDK's `unknown request`; the log keeps the
        // error, and the block gives the module's own code.
        let (_, _, log) =
            refusal(by(&world, &signer, "alice", vec![hosting_exec_grant(&bad)]).await);
        assert!(log.contains("invalid hosting message"), "{case}: {log}");
        let in_the_block = {
            let (ports, _life) = ports_naming(&world, &signer, &["alice"]);
            let shown = ports.chain.reading().estimate_of_gas(200_000).unwrap();

            ports
                .chain
                .submit(
                    &[KeyLabel::parse("alice").unwrap()],
                    vec![hosting_exec_grant(&bad)],
                    &shown,
                )
                .await
        };
        let (codespace, code, log) = refusal(in_the_block);
        assert_eq!(
            (codespace.as_str(), code),
            ("identity", 26),
            "{case}: {log}"
        );
    }
    assert!(grants_of_bob(&world, &signer).await.is_empty());

    let granted = listing(std::slice::from_ref(&send), Some(identity_subject));
    by(&world, &signer, "alice", vec![hosting_exec_grant(&granted)])
        .await
        .unwrap();
    let grants = grants_of_bob(&world, &signer).await;
    let [grant] = grants.as_slice() else {
        panic!("one grant: {grants:?}");
    };
    let authorization = grant.authorization.clone().unwrap();
    assert_eq!(authorization.type_url, HostingExecAuthorization::type_url());
    assert_eq!(
        HostingExecAuthorization::decode(authorization.value.as_ref()).unwrap(),
        granted,
        "the list and the budget subject are recorded as given"
    );

    by(
        &world,
        &signer,
        "bob",
        vec![hosting_exec_by_bob(vec![hosted_send(1)])],
    )
    .await
    .unwrap();
    for inner in [vec![hosted_close(1)], vec![hosted_send(1), hosted_close(1)]] {
        let (_, _, log) = refusal(
            by(
                &world,
                &signer,
                "bob",
                vec![hosting_exec_by_bob(inner.clone())],
            )
            .await,
        );
        assert!(log.contains("not allowed") && log.contains(&close), "{log}");
        let (ports, _life) = ports_naming(&world, &signer, &["bob"]);
        let shown = ports.chain.reading().estimate_of_gas(200_000).unwrap();
        let in_the_block = ports
            .chain
            .submit(
                &[KeyLabel::parse("bob").unwrap()],
                vec![hosting_exec_by_bob(inner)],
                &shown,
            )
            .await;
        let (codespace, code, log) = refusal(in_the_block);
        assert_eq!((codespace.as_str(), code), ("identity", 6), "{log}");
        assert!(log.contains(&close), "{log}");
    }
    assert_eq!(
        grants_of_bob(&world, &signer).await.len(),
        1,
        "the grant stays"
    );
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

/// `alice`'s periodic allowance to `deploy`: `period_limit` uakt a period of `period_seconds`,
/// with the total limit `total` (none when empty) until `until`, for `MsgExec` alone when
/// `wrapped`, else for every type. As a client writes it: the chain's `period_can_spend` and
/// `period_reset` unset.
fn periodic_allowance(
    total: &[u128],
    period_limit: &[Coin],
    period_seconds: i64,
    until: Option<UnixTime>,
    wrapped: bool,
) -> TxMessage {
    let periodic = PeriodicAllowance {
        basic: Some(BasicAllowance {
            spend_limit: total.iter().map(|amount| uakt(*amount)).collect(),
            expiration: until.map(|until| Timestamp {
                seconds: until.seconds,
                nanos: i32::try_from(until.nanoseconds).unwrap(),
            }),
        }),
        period: Some(Duration {
            seconds: period_seconds,
            nanos: 0,
        }),
        period_spend_limit: period_limit.to_vec(),
        period_can_spend: Vec::new(),
        period_reset: None,
    };
    let allowance = if wrapped {
        any_of(&AllowedMsgAllowance {
            allowance: Some(any_of(&periodic)),
            allowed_messages: vec![MsgExec::type_url()],
        })
    } else {
        any_of(&periodic)
    };

    TxMessage::of(&MsgGrantAllowance {
        granter: address("alice"),
        grantee: address("deploy"),
        allowance: Some(allowance),
    })
}

/// The periodic allowance `alice` gives `deploy` as the chain holds it now, with the types it
/// pays for when it is wrapped.
async fn periodic_held(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
) -> (PeriodicAllowance, Vec<String>) {
    let (ports, _life) = ports_naming(world, signer, &[]);
    let held = ports
        .chain
        .reading()
        .query(
            ALLOWANCE,
            &QueryAllowanceRequest {
                granter: address("alice"),
                grantee: address("deploy"),
            },
        )
        .await
        .unwrap()
        .allowance
        .and_then(|grant| grant.allowance)
        .expect("the pair holds an allowance");
    if held.type_url == AllowedMsgAllowance::type_url() {
        let wrapped = AllowedMsgAllowance::decode(held.value.as_ref()).unwrap();
        let inner = wrapped.allowance.expect("an allowance inside");

        return (
            PeriodicAllowance::decode(inner.value.as_ref()).unwrap(),
            wrapped.allowed_messages,
        );
    }

    (
        PeriodicAllowance::decode(held.value.as_ref()).unwrap(),
        Vec::new(),
    )
}

/// `x/feegrant`'s `PeriodicAllowance` as the SDK's v0.2.0, alone or inside an
/// `AllowedMsgAllowance`: the grant stores it as given, with `period_can_spend` and `period_reset`
/// unset, since the keeper sets neither; the first fee it pays sets both (`tryResetPeriod`: the
/// reset one period after that block) and lowers `period_can_spend` by it; a fee above what is
/// left of the period is `period limit: fee limit exceeded` and takes nothing; once a block's time
/// is not before `period_reset` the period starts again with the limit of a period, the lesser of
/// it and the total limit that is left when it has one; a total limit used up removes the
/// allowance; an expiration passed is `absolute limit: fee allowance expired`.
#[scenario]
async fn a_periodic_allowance_pays_up_to_its_limit_in_each_period_and_starts_again_after_it() {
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
    let started = world.node.block_time();

    // The fee of a delegated transaction at the localnet's price is 5250 uakt: two a period.
    by(
        &world,
        &signer,
        "alice",
        vec![periodic_allowance(&[], &[uakt(10_500)], 86_400, None, true)],
    )
    .await
    .unwrap();
    let (held, allowed) = periodic_held(&world, &signer).await;
    assert_eq!(allowed, exec);
    assert_eq!(held.period_spend_limit, [uakt(10_500)]);
    assert_eq!(held.period.unwrap().seconds, 86_400);
    assert!(held.period_can_spend.is_empty() && held.period_reset.is_none());
    assert!(held.basic.unwrap().spend_limit.is_empty());

    assert_eq!(deploy().await.unwrap().fee.amount.as_str(), "5250");
    let (held, _) = periodic_held(&world, &signer).await;
    assert_eq!(held.period_can_spend, [uakt(5_250)]);
    let reset = held
        .period_reset
        .expect("the first fee sets the reset")
        .seconds;
    assert!(
        (started.seconds + 86_400..started.seconds + 86_400 + 600).contains(&reset),
        "{reset}"
    );
    deploy().await.unwrap();
    let (_, _, log) = refusal(deploy().await);
    assert!(log.contains("period limit: fee limit exceeded"), "{log}");
    let (held, _) = periodic_held(&world, &signer).await;
    assert!(held.period_can_spend.is_empty(), "the refusal took nothing");

    world.node.commit_block_at(UnixTime {
        seconds: reset + 1,
        nanoseconds: 0,
    });
    deploy().await.unwrap();
    let (held, _) = periodic_held(&world, &signer).await;
    assert_eq!(held.period_can_spend, [uakt(5_250)]);
    assert!(held.period_reset.unwrap().seconds > reset + 86_000);

    // A total limit lowers with every fee, and the period starts again with the lesser.
    let (world, signer) = grant_world();
    by(
        &world,
        &signer,
        "alice",
        vec![grant_of_send("deploy", None)],
    )
    .await
    .unwrap();
    let deploy = || by(&world, &signer, "deploy", vec![alice_sends()]);
    by(
        &world,
        &signer,
        "alice",
        vec![periodic_allowance(
            &[15_750],
            &[uakt(10_500)],
            86_400,
            None,
            true,
        )],
    )
    .await
    .unwrap();
    deploy().await.unwrap();
    deploy().await.unwrap();
    let (held, _) = periodic_held(&world, &signer).await;
    let reset = held.period_reset.unwrap().seconds;
    assert_eq!(held.basic.unwrap().spend_limit, [uakt(5_250)]);
    world.node.commit_block_at(UnixTime {
        seconds: reset + 1,
        nanoseconds: 0,
    });
    deploy().await.unwrap();
    let (codespace, code, log) = refusal(deploy().await);
    assert_eq!((codespace.as_str(), code), ("sdk", 6), "{log}");
    assert!(log.contains("fee-grant not found"), "{log}");

    // Alone, it pays for every type of message; its period is a limit of its own.
    let (world, signer) = grant_world();
    by(
        &world,
        &signer,
        "alice",
        vec![grant_of_send("deploy", None)],
    )
    .await
    .unwrap();
    let deploy = || by(&world, &signer, "deploy", vec![alice_sends()]);
    by(
        &world,
        &signer,
        "alice",
        vec![periodic_allowance(&[], &[uakt(5_250)], 86_400, None, false)],
    )
    .await
    .unwrap();
    let (held, allowed) = periodic_held(&world, &signer).await;
    assert!(allowed.is_empty());
    assert_eq!(held.period_spend_limit, [uakt(5_250)]);
    deploy().await.unwrap();
    let (_, _, log) = refusal(deploy().await);
    assert!(log.contains("period limit: fee limit exceeded"), "{log}");

    // Its expiration is the absolute limit.
    let (world, signer) = grant_world();
    by(
        &world,
        &signer,
        "alice",
        vec![grant_of_send("deploy", None)],
    )
    .await
    .unwrap();
    by(
        &world,
        &signer,
        "alice",
        vec![periodic_allowance(
            &[],
            &[uakt(1_000_000)],
            86_400,
            Some(between_the_next_two_blocks(&world)),
            true,
        )],
    )
    .await
    .unwrap();
    let (codespace, code, log) = refusal(by(&world, &signer, "deploy", vec![alice_sends()]).await);
    assert_eq!((codespace.as_str(), code), ("feegrant", 3), "{log}");
    assert!(
        log.contains("absolute limit: fee allowance expired"),
        "{log}"
    );
}

/// `ValidateBasic` of the SDK's `PeriodicAllowance`: its limit of a period is positive and in the
/// currency of the total limit, and its period is not negative; each refusal is the SDK's, and
/// grants nothing.
#[scenario]
async fn a_periodic_allowance_that_does_not_validate_is_refused_as_the_sdk_refuses_it() {
    let (world, signer) = grant_world();
    let refused = |message: TxMessage| {
        let (world, signer) = (&world, &signer);

        async move {
            let outcome = by(world, signer, "alice", vec![message]).await;

            refusal(outcome)
        }
    };

    let (codespace, _, log) = refused(periodic_allowance(&[], &[], 86_400, None, true)).await;
    assert_eq!(codespace, "sdk");
    assert!(log.contains("spend limit must be positive"), "{log}");
    let (codespace, _, log) = refused(periodic_allowance(
        &[1_000],
        &[Coin {
            denom: "uact".to_owned(),
            amount: "5".to_owned(),
        }],
        86_400,
        None,
        true,
    ))
    .await;
    assert_eq!(codespace, "sdk");
    assert!(
        log.contains("period spend limit has different currency than basic spend limit"),
        "{log}"
    );
    let (_, _, log) = refused(periodic_allowance(&[], &[uakt(5)], -1, None, true)).await;
    assert!(
        log.contains("negative clock step: invalid duration"),
        "{log}"
    );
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
    assert!(asked.is_err(), "no refusal granted anything: {asked:?}");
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
/// refused by the ante handler: in a simulation and at `check_tx`, with the identity module's
/// `not allowed` (6).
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
            "/aura.identity.v1.MsgSetEncryptionKey must be signed by its key, not sent inside \
             another message (ID-67): not allowed"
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
    assert_eq!((refused.codespace.as_str(), refused.code), ("identity", 6));
}

/// The decorator of ID-67 runs after the fee, the signatures and the sequence (`aura-node`'s
/// `MessageTreeDecorator`): a transaction whose payer cannot pay is refused for the fee, and one
/// at a wrong sequence for the sequence, whatever it carries.
#[scenario]
async fn the_decorator_of_id_67_runs_after_the_fee_and_the_sequence() {
    let world = ExampleWorld::new();
    let nested = any_of(&MsgExec {
        grantee: address("bob"),
        msgs: vec![Any {
            type_url: OUTSIDE_AUTHZ[0].to_owned(),
            value: Default::default(),
        }],
    });
    let exec = any_of(&MsgExec {
        grantee: address("bob"),
        msgs: vec![nested],
    });

    let poor = broadcast(
        &world,
        &tx_bytes(&bobs("999999999999", 150_000), vec![exec.clone()], true).await,
    );
    assert_eq!(
        (poor["codespace"].clone(), poor["code"].clone()),
        (json!("sdk"), json!(5))
    );
    let mut late = bobs("3750", 150_000);
    late.sequence = 9;
    let late = broadcast(&world, &tx_bytes(&late, vec![exec], true).await);
    assert_eq!(
        (late["codespace"].clone(), late["code"].clone()),
        (json!("sdk"), json!(32))
    );
}

/// The log and the code of the block's refusal of `message` signed by `key`: the substitute's
/// simulation answers every refusal as `unknown request`, the block gives the module's own code.
async fn in_the_block(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    key: &str,
    message: TxMessage,
) -> (String, u32, String) {
    let (ports, _life) = ports_naming(world, signer, &[key]);
    let shown = ports.chain.reading().estimate_of_gas(200_000).unwrap();
    let outcome = ports
        .chain
        .submit(&[KeyLabel::parse(key).unwrap()], vec![message], &shown)
        .await;

    refusal(outcome)
}

fn hosting_exec_by(key: &str, identity_id: u64, inner: Vec<Any>) -> TxMessage {
    TxMessage::of(&MsgHostingExec {
        signer: address(key),
        identity_id,
        msgs: inner,
    })
}

/// The keeper's checks of a `MsgHostingExec` (ID-74, `hosting.go`), each with the chain's code:
/// 1 to 16 messages (`ErrInvalidHostingMsg`, 26); each type on the application's list (26);
/// each message's only signer the hosting account of `identity_id` (26); then the signer the
/// active key of `identity_id` (`ErrNotAllowed`, 6) and of a top-level identity
/// (`ErrNotTopLevel`, 7). A message that passes every check is executed, as
/// `a_hosting_exec_sends_from_the_hosting_account` shows.
#[scenario]
async fn a_hosting_exec_is_checked_as_the_keeper_checks_it() {
    let (world, signer) = grant_world();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/ci", "acme", &bob);
    let owned = world.aura.identity("acme/ci").unwrap().id;
    let out_of_the_list = any_of(&aura_chain_sdk::aura::service::v1::MsgCreateService {
        signer: x_ports::chain::identity::hosting_account(1).to_string(),
        ..Default::default()
    });
    let other_signer = any_of(&MsgSend {
        from_address: address("alice"),
        to_address: address("bob"),
        amount: vec![uakt(1)],
    });
    let swap_to_another = any_of(&aura_chain_sdk::aura::bme::v1::MsgBurnMint {
        owner: x_ports::chain::identity::hosting_account(1).to_string(),
        to: address("bob"),
        ..Default::default()
    });
    let deposit_into_another = any_of(&aura_chain_sdk::aura::escrow::v1::MsgAccountDeposit {
        signer: x_ports::chain::identity::hosting_account(1).to_string(),
        id: Some(aura_chain_sdk::aura::escrow::id::v1::Account {
            scope: aura_chain_sdk::aura::escrow::id::v1::Scope::Deployment as i32,
            xid: format!("{}/1", address("bob")),
        }),
        ..Default::default()
    });
    let too_many = (0..17).map(|_| hosted_send(1)).collect();
    let nested = vec![any_of(&MsgHostingExec::default())];

    for (case, key, identity_id, inner, code) in [
        ("no message", "alice", 1, vec![], 26),
        ("17 messages", "alice", 1, too_many, 26),
        ("a MsgHostingExec inside", "alice", 1, nested, 26),
        ("a type off the list", "alice", 1, vec![out_of_the_list], 26),
        ("another signer", "alice", 1, vec![other_signer], 26),
        (
            "the hosting account of another identity",
            "alice",
            1,
            vec![hosted_send(2)],
            26,
        ),
        (
            "a swap to another address",
            "alice",
            1,
            vec![swap_to_another],
            26,
        ),
        (
            "a deposit into another's escrow",
            "alice",
            1,
            vec![deposit_into_another],
            26,
        ),
        (
            "the active key of another identity",
            "alice",
            2,
            vec![hosted_send(2)],
            6,
        ),
        (
            "an owned identity",
            "bob",
            owned,
            vec![hosted_send(owned)],
            7,
        ),
    ] {
        let (codespace, got, log) = in_the_block(
            &world,
            &signer,
            key,
            hosting_exec_by(key, identity_id, inner),
        )
        .await;
        assert_eq!(
            (codespace.as_str(), got),
            ("identity", code),
            "{case}: {log}"
        );
    }

    let ok = by(
        &world,
        &signer,
        "alice",
        vec![hosting_exec_by("alice", 1, vec![hosted_send(1)])],
    )
    .await;
    assert!(ok.is_ok(), "{ok:?}");

    // `IdentityByActiveKey` refuses a disabled identity (`ErrIdentityDisabled`, 9), here one in
    // an owner's space (ID-33).
    world.aura.disable_identity("acme/ci");
    let (codespace, code, log) = in_the_block(
        &world,
        &signer,
        "bob",
        hosting_exec_by("bob", owned, vec![hosted_send(owned)]),
    )
    .await;
    assert_eq!((codespace.as_str(), code), ("identity", 9), "{log}");
}

/// The balance of `address` in uakt on the node, 0 for an account the node has not.
fn balance_of(world: &ExampleWorld, address: &x_core::Address) -> u128 {
    world
        .node
        .account(address)
        .and_then(|account| {
            account
                .balances
                .iter()
                .find(|(denom, _)| denom == "uakt")
                .map(|(_, amount)| *amount)
        })
        .unwrap_or(0)
}

/// Sets the balance of the hosting account of the identity `identity_id` to `amount` uakt,
/// with no other coin.
fn fund_hosting(world: &ExampleWorld, identity_id: u64, amount: u128) {
    let account = x_ports::chain::identity::hosting_account(identity_id);
    let number = world
        .node
        .account(&account)
        .map_or(900 + identity_id, |held| held.account_number);
    world.node.set_account(
        &account,
        NodeAccount::base(number, 0, vec![("uakt".to_owned(), amount)]),
    );
}

/// A `MsgCreateService` of a public `xagent` named `name`, signed by the key `key`.
fn create_service_by(key: &str, name: &str) -> TxMessage {
    TxMessage::of(&aura_chain_sdk::aura::service::v1::MsgCreateService {
        signer: address(key),
        name: name.to_owned(),
        kind: "xagent".to_owned(),
        capabilities_hash: vec![7; 32].into(),
        sealed: false,
    })
}

/// SV-9: `MsgCreateService` takes the deposit from the hosting account of the service's
/// organization, not from its signer, and fails with the bank's `insufficient funds` (`sdk` 5)
/// when that account holds less, whatever the signer holds; the signer pays the fee only. The
/// organization of an identity in a namespace is its owner (SV-38).
#[scenario]
async fn a_service_takes_its_deposit_from_the_hosting_account_of_its_organization() {
    let (world, signer) = grant_world();
    let hosting = x_ports::chain::identity::hosting_account(1);
    let alice = substitute_public_key("alice").address();
    let deposit = x_ports_substitute::aura::SERVICE_DEPOSIT;

    // One uakt short: refused, nothing taken from either account but the fee, which a refused
    // transaction keeps.
    fund_hosting(&world, 1, deposit - 1);
    let before = balance_of(&world, &alice);
    let (codespace, code, log) = in_the_block(
        &world,
        &signer,
        "alice",
        create_service_by("alice", "agent"),
    )
    .await;
    assert_eq!((codespace.as_str(), code), ("sdk", 5), "{log}");
    assert_eq!(balance_of(&world, &hosting), deposit - 1);
    assert!(
        before - balance_of(&world, &alice) < deposit,
        "alice paid the deposit"
    );

    // Exactly the deposit: the account is emptied, the signer pays the fee.
    fund_hosting(&world, 1, deposit);
    let before = balance_of(&world, &alice);
    by(
        &world,
        &signer,
        "alice",
        vec![create_service_by("alice", "agent")],
    )
    .await
    .unwrap();
    assert_eq!(balance_of(&world, &hosting), 0);
    let paid = before - balance_of(&world, &alice);
    assert!(
        paid > 0 && paid < deposit,
        "alice paid {paid}, the fee only"
    );

    // An identity in the space of `acme` creates its service from the account of `acme`.
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/ci", "acme", &bob);
    fund_hosting(&world, 1, deposit);
    let before = balance_of(&world, &bob);
    by(
        &world,
        &signer,
        "bob",
        vec![create_service_by("bob", "ci-agent")],
    )
    .await
    .unwrap();
    assert_eq!(balance_of(&world, &hosting), 0);
    assert!(
        before - balance_of(&world, &bob) < deposit,
        "bob paid the deposit"
    );
}

/// ID-74: `MsgHostingExec` executes its messages with the hosting account as the signer: a
/// `MsgSend` moves coins out of it through the bank, and a short account is the bank's
/// `insufficient funds` (`sdk` 5), which reverts the whole message. A message the substitute does
/// not model, here a deployment's, is refused with `sdk` 6 and changes nothing.
#[scenario]
async fn a_hosting_exec_sends_from_the_hosting_account() {
    let (world, signer) = grant_world();
    let hosting = x_ports::chain::identity::hosting_account(1);
    let carol = substitute_public_key("carol").address();
    let send = |amount: u128| {
        any_of(&MsgSend {
            from_address: hosting.to_string(),
            to_address: carol.to_string(),
            amount: vec![uakt(amount)],
        })
    };
    fund_hosting(&world, 1, 10);

    by(
        &world,
        &signer,
        "alice",
        vec![hosting_exec_by("alice", 1, vec![send(4)])],
    )
    .await
    .unwrap();
    assert_eq!(
        (balance_of(&world, &hosting), balance_of(&world, &carol)),
        (6, 4)
    );

    // The second message is short: the first is undone too.
    let (codespace, code, log) = in_the_block(
        &world,
        &signer,
        "alice",
        hosting_exec_by("alice", 1, vec![send(5), send(5)]),
    )
    .await;
    assert_eq!((codespace.as_str(), code), ("sdk", 5), "{log}");
    assert_eq!(
        (balance_of(&world, &hosting), balance_of(&world, &carol)),
        (6, 4)
    );

    let (codespace, code, log) = in_the_block(
        &world,
        &signer,
        "alice",
        hosting_exec_by("alice", 1, vec![send(1), hosted_close_group(1)]),
    )
    .await;
    // The substitute models the deployment, lease and close of a replica, and no group message.
    // The same code as the `IDENTITY` acceptance the node does not simulate: `invalid request`.
    assert_eq!((codespace.as_str(), code), ("sdk", 18), "{log}");
    assert!(
        log.contains("message 1 of the hosting account")
            && log.contains("does not simulate")
            && log.contains("MsgCloseGroup"),
        "{log}"
    );
    assert_eq!(
        (balance_of(&world, &hosting), balance_of(&world, &carol)),
        (6, 4)
    );

    // Draining it empties the account: all the rest, through the owner's own message.
    by(
        &world,
        &signer,
        "alice",
        vec![hosting_exec_by("alice", 1, vec![send(6)])],
    )
    .await
    .unwrap();
    assert_eq!(
        (balance_of(&world, &hosting), balance_of(&world, &carol)),
        (0, 10)
    );
}

/// The bank checks a `MsgSend` inside a `MsgHostingExec` when it runs it, not the keeper before
/// (`MsgSend` has no `ValidateBasic` and `CheckHostingMsg` takes it): an address that is none is
/// `invalid address` (`sdk` 7, "invalid to address"), no coin, a coin of 0, coins not sorted by
/// denomination and a denomination twice are `invalid coins` (`sdk` 10), each "message N of the
/// hosting account", after the earlier messages ran and after the checks of the signer and of
/// the identity, which come first; the bank's `insufficient funds` says the same.
#[scenario]
async fn a_send_inside_a_hosting_exec_is_valid_as_the_banks_msg_send_is() {
    let (world, signer) = grant_world();
    let hosting = x_ports::chain::identity::hosting_account(1).to_string();
    fund_hosting(&world, 1, 10);
    let coin = |denom: &str, amount: &str| Coin {
        denom: denom.to_owned(),
        amount: amount.to_owned(),
    };
    let send = |to: &str, amount: Vec<Coin>| {
        any_of(&MsgSend {
            from_address: hosting.clone(),
            to_address: to.to_owned(),
            amount,
        })
    };

    for (case, inner) in [
        ("no address", send("nobody", vec![uakt(1)])),
        ("no coin", send(&address("bob"), vec![])),
        (
            "a coin of 0",
            send(&address("bob"), vec![coin("uakt", "0")]),
        ),
        (
            "not sorted",
            send(&address("bob"), vec![coin("uusd", "1"), coin("uakt", "1")]),
        ),
        (
            "a denomination twice",
            send(&address("bob"), vec![coin("uakt", "1"), coin("uakt", "1")]),
        ),
    ] {
        let (codespace, code, log) = in_the_block(
            &world,
            &signer,
            "alice",
            hosting_exec_by("alice", 1, vec![hosted_send(1), inner]),
        )
        .await;
        let want = if case == "no address" { 7 } else { 10 };
        assert_eq!((codespace.as_str(), code), ("sdk", want), "{case}: {log}");
        assert!(
            log.contains("message 1 of the hosting account"),
            "{case}: {log}"
        );
        assert_eq!(
            balance_of(&world, &x_ports::chain::identity::hosting_account(1)),
            10
        );
    }
    let (_, _, log) = in_the_block(
        &world,
        &signer,
        "alice",
        hosting_exec_by("alice", 1, vec![send("nobody", vec![uakt(1)])]),
    )
    .await;
    assert!(log.contains("invalid to address"), "{log}");

    // The checks of the signer and of the identity come first: the key of `acme` naming another
    // identity is `not allowed` whatever its messages hold.
    let bad_send = any_of(&MsgSend {
        from_address: x_ports::chain::identity::hosting_account(2).to_string(),
        to_address: "nobody".to_owned(),
        amount: vec![],
    });
    let (codespace, code, log) = in_the_block(
        &world,
        &signer,
        "alice",
        hosting_exec_by("alice", 2, vec![bad_send]),
    )
    .await;
    assert_eq!((codespace.as_str(), code), ("identity", 6), "{log}");

    let (codespace, code, log) = in_the_block(
        &world,
        &signer,
        "alice",
        hosting_exec_by("alice", 1, vec![send(&address("bob"), vec![uakt(11)])]),
    )
    .await;
    assert_eq!((codespace.as_str(), code), ("sdk", 5), "{log}");
    assert!(log.contains("message 0 of the hosting account"), "{log}");
    assert_eq!(
        balance_of(&world, &x_ports::chain::identity::hosting_account(1)),
        10
    );
}

/// ID-12, ID-35, ID-44: a deletion is refused for a service of the identity and for a live
/// identity in its space (`identity` 12), for a signer that does not control it (`identity` 6)
/// and for a tombstone (`identity` 11); the one that succeeds refunds exactly the identity's
/// deposit to the signer, whose balance falls by the fee only.
#[scenario]
async fn the_deletion_of_an_identity_is_refused_as_the_keeper_refuses_it() {
    let (world, signer) = grant_world();
    let bob = substitute_public_key("bob").address();
    world.aura.add_identity("delta-team", &bob, &bob);
    let delta = world.aura.identity("delta-team").unwrap().id;
    let delete = |key: &str, id: u64| {
        TxMessage::of(&aura_chain_sdk::aura::identity::v1::MsgDeleteIdentity {
            signer: address(key),
            identity_id: id,
        })
    };
    let refused_as = |code: u32, (codespace, got, log): (String, u32, String)| {
        assert_eq!((codespace.as_str(), got), ("identity", code), "{log}");
    };

    // A service of the identity blocks it; so does a live identity in its space.
    let echo_key = address_of_key("echo");
    world.aura.add_identity("echo-team", &bob, &echo_key);
    let echo = world.aura.identity("echo-team").unwrap().id;
    world
        .aura
        .add_service("delta-team", "api", "xmcp", &[7; 32]);
    world
        .aura
        .add_owned_identity("echo-team/ci", "echo-team", &address_of_key("owned"));
    refused_as(
        12,
        in_the_block(&world, &signer, "bob", delete("bob", delta)).await,
    );
    refused_as(
        12,
        in_the_block(&world, &signer, "bob", delete("bob", echo)).await,
    );

    // Another key does not control the identity.
    refused_as(
        6,
        in_the_block(&world, &signer, "alice", delete("alice", delta)).await,
    );

    // Once the space is empty, the deletion succeeds, refunds the deposit to the signer, and its
    // tombstone is refused as deleted.
    world.aura.delete_identity("echo-team/ci");
    let before = balance_of(&world, &bob);
    let submitted = by(&world, &signer, "bob", vec![delete("bob", echo)])
        .await
        .unwrap();
    let fee: u128 = submitted.fee.amount.to_string().parse().unwrap();
    assert_eq!(
        balance_of(&world, &bob),
        before + x_ports_substitute::aura::TOP_LEVEL_DEPOSIT - fee
    );
    refused_as(
        11,
        in_the_block(&world, &signer, "bob", delete("bob", echo)).await,
    );
}

fn address_of_key(label: &str) -> x_core::Address {
    substitute_public_key(label).address()
}

/// ID-35, ID-71: a counted balance on the hosting account of a top-level identity blocks its
/// deletion (`ErrIdentityHoldsObjects`, `identity` 12) and the `IDENTITY` acceptance of its
/// control key (`ErrTransferBlocked`, `identity` 25, before the substitute's own refusal of that
/// mode); the owner drains the account with `MsgHostingExec` of `MsgSend`, and the deletion then
/// succeeds and refunds the deposit to the signer. An identity in a namespace has no account of
/// its own, so a balance at the address of its identifier blocks nothing.
#[scenario]
async fn a_balance_on_the_hosting_account_blocks_deletion_and_takeover_until_it_is_drained() {
    let (world, signer) = grant_world();
    let bob = substitute_public_key("bob").address();
    let carol = substitute_public_key("carol").address();
    let control = substitute_public_key("echo-control").address();
    world.aura.add_identity("delta-team", &bob, &bob);
    let delta = world.aura.identity("delta-team").unwrap().id;
    world.aura.add_identity("echo-team", &control, &control);
    let echo = world.aura.identity("echo-team").unwrap().id;
    fund_hosting(&world, delta, 7);
    fund_hosting(&world, echo, 7);
    world.aura.offer_control_key(
        "echo-team",
        &bob,
        TransferMode::Identity,
        Some(&carol),
        None,
    );
    let delete = || {
        TxMessage::of(&aura_chain_sdk::aura::identity::v1::MsgDeleteIdentity {
            signer: address("bob"),
            identity_id: delta,
        })
    };
    let accept = any_of(&MsgAcceptKey {
        key: bob.to_string(),
        name: "echo-team".to_owned(),
        role: KeyRole::Control as i32,
        transfer_mode: TransferMode::Identity as i32,
        refund_address: carol.to_string(),
        ..Default::default()
    });

    let (codespace, code, log) = in_the_block(&world, &signer, "bob", delete()).await;
    assert_eq!((codespace.as_str(), code), ("identity", 12), "{log}");
    assert_eq!(
        world.aura.identity("delta-team").unwrap().status,
        1,
        "still enabled"
    );

    let sequence = Cell::new(world.node.account(&bob).unwrap().sequence);
    let (codespace, answered) = outcome(&world, &sequence, accept).await;
    assert_eq!((codespace.as_str(), answered), ("identity", 25));
    assert_eq!(
        world.aura.identity("echo-team").unwrap().control_key,
        control.to_string()
    );

    // The owner drains the account: the coins go to `carol`, the deletion follows.
    let drain = any_of(&MsgSend {
        from_address: x_ports::chain::identity::hosting_account(delta).to_string(),
        to_address: carol.to_string(),
        amount: vec![uakt(7)],
    });
    by(
        &world,
        &signer,
        "bob",
        vec![hosting_exec_by("bob", delta, vec![drain])],
    )
    .await
    .unwrap();
    let before = balance_of(&world, &bob);
    by(&world, &signer, "bob", vec![delete()]).await.unwrap();
    let deleted = world.aura.identity("delta-team").unwrap();
    assert_eq!(deleted.status, 3, "deleted");
    assert!(
        balance_of(&world, &bob) + 100_000 > before + x_ports_substitute::aura::TOP_LEVEL_DEPOSIT,
        "the deposit went back to the signer"
    );

    // An identity in a namespace has no account: coins at the address its identifier derives
    // hold nothing, so its controller, the active key of its owner, deletes it.
    world.aura.add_owned_identity("acme/ci", "acme", &bob);
    let owned = world.aura.identity("acme/ci").unwrap().id;
    fund_hosting(&world, owned, 7);
    let delete_owned = TxMessage::of(&aura_chain_sdk::aura::identity::v1::MsgDeleteIdentity {
        signer: address("alice"),
        identity_id: owned,
    });
    by(&world, &signer, "alice", vec![delete_owned])
        .await
        .unwrap();
    assert_eq!(world.aura.identity("acme/ci").unwrap().status, 3, "deleted");
}

/// Gives the account of the test key `key` `amount` of `denom` next to what it holds.
fn give(world: &ExampleWorld, key: &str, denom: &str, amount: u128) {
    let address = substitute_public_key(key).address();
    let mut account = world
        .node
        .account(&address)
        .expect("the key has an account");
    account.balances.retain(|(held, _)| held != denom);
    account.balances.push((denom.to_owned(), amount));
    world.node.set_account(&address, account);
}

/// Sets the balance of the hosting account of the identity `identity_id` to `amount` of `denom`
/// only, as a module's payout or the state before the identity (ID-73) leaves it.
fn fund_hosting_with(world: &ExampleWorld, identity_id: u64, denom: &str, amount: u128) {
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

/// The balance of `address` in `denom` on the node.
fn held_of(world: &ExampleWorld, address: &x_core::Address, denom: &str) -> u128 {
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

/// A `MsgSend` of `amount` of `denom` from the test key `key` to the hosting account of the
/// identity `identity_id`.
fn send_to_hosting(key: &str, identity_id: u64, denom: &str, amount: u128) -> TxMessage {
    TxMessage::of(&MsgSend {
        from_address: address(key),
        to_address: x_ports::chain::identity::hosting_account(identity_id).to_string(),
        amount: vec![Coin {
            denom: denom.to_owned(),
            amount: amount.to_string(),
        }],
    })
}

/// A `MsgSend` of `amount` of `denom` from the hosting account of the identity `identity_id` to
/// `bob`.
fn hosted_send_of(identity_id: u64, denom: &str, amount: u128) -> Any {
    any_of(&MsgSend {
        from_address: x_ports::chain::identity::hosting_account(identity_id).to_string(),
        to_address: address("bob"),
        amount: vec![Coin {
            denom: denom.to_owned(),
            amount: amount.to_string(),
        }],
    })
}

/// ID-73: a send of a user to a hosting account carries `uact` or `uakt` only; any other
/// denomination is `ErrDenomNotAccepted` (`identity` 32) from the bank's send restriction, which
/// runs before the balance is touched, so nothing moves.
#[scenario]
async fn a_hosting_account_receives_only_uact_and_uakt() {
    let (world, signer) = grant_world();
    let hosting = x_ports::chain::identity::hosting_account(1);
    give(&world, "bob", "ufoo", 10);
    give(&world, "bob", "uact", 10);

    let (codespace, code, log) =
        in_the_block(&world, &signer, "bob", send_to_hosting("bob", 1, "ufoo", 3)).await;
    assert_eq!((codespace.as_str(), code), ("identity", 32), "{log}");
    assert_eq!(held_of(&world, &hosting, "ufoo"), 0);
    assert_eq!(held_of(&world, &address_of_key("bob"), "ufoo"), 10);

    for denom in ["uact", "uakt"] {
        let held_before = held_of(&world, &hosting, denom);
        by(
            &world,
            &signer,
            "bob",
            vec![send_to_hosting("bob", 1, denom, 3)],
        )
        .await
        .unwrap();
        assert_eq!(held_of(&world, &hosting, denom), held_before + 3, "{denom}");
    }

    // A send to any other account takes any denomination.
    by(
        &world,
        &signer,
        "bob",
        vec![TxMessage::of(&MsgSend {
            from_address: address("bob"),
            to_address: address("carol"),
            amount: vec![Coin {
                denom: "ufoo".to_owned(),
                amount: "2".to_owned(),
            }],
        })],
    )
    .await
    .unwrap();
}

/// ID-73: the hosting account sends no denomination but `uact` and `uakt` either: a `MsgSend`
/// of another one inside a `MsgHostingExec` is `ErrDenomNotAccepted` (`identity` 32), "message N
/// of the hosting account" as the keeper wraps it, and reverts the whole message; the two
/// denominations go out.
#[scenario]
async fn a_hosting_account_sends_only_uact_and_uakt() {
    let (world, signer) = grant_world();
    let hosting = x_ports::chain::identity::hosting_account(1);
    let bob = address_of_key("bob");
    world.node.set_account(
        &hosting,
        NodeAccount::base(
            901,
            0,
            vec![
                ("uact".to_owned(), 5),
                ("uakt".to_owned(), 5),
                ("ufoo".to_owned(), 5),
            ],
        ),
    );

    let (codespace, code, log) = in_the_block(
        &world,
        &signer,
        "alice",
        hosting_exec_by(
            "alice",
            1,
            vec![hosted_send_of(1, "uakt", 1), hosted_send_of(1, "ufoo", 1)],
        ),
    )
    .await;
    assert_eq!((codespace.as_str(), code), ("identity", 32), "{log}");
    assert!(log.contains("message 1 of the hosting account"), "{log}");
    assert_eq!(
        held_of(&world, &hosting, "uakt"),
        5,
        "the first send is undone"
    );
    assert_eq!(held_of(&world, &hosting, "ufoo"), 5);

    let before = held_of(&world, &bob, "uact");
    by(
        &world,
        &signer,
        "alice",
        vec![hosting_exec_by(
            "alice",
            1,
            vec![hosted_send_of(1, "uact", 2), hosted_send_of(1, "uakt", 2)],
        )],
    )
    .await
    .unwrap();
    assert_eq!(held_of(&world, &bob, "uact"), before + 2);
    assert_eq!(held_of(&world, &hosting, "uakt"), 3);
}

/// ID-35, ID-71, ID-73: only `uact` and `uakt` of the hosting account count. A balance of another
/// denomination, which only a module's payout or the time before the identity leaves there,
/// blocks neither the deletion nor the `IDENTITY` acceptance (it reaches the substitute's own
/// refusal of that mode, `sdk` 18); a balance of either of the two does (`identity` 12, 25).
#[scenario]
async fn only_uact_and_uakt_on_the_hosting_account_block_deletion_and_takeover() {
    let (world, signer) = grant_world();
    let bob = substitute_public_key("bob").address();
    let carol = substitute_public_key("carol").address();
    let control = substitute_public_key("echo-control").address();
    world.aura.add_identity("delta-team", &bob, &bob);
    let delta = world.aura.identity("delta-team").unwrap().id;
    world.aura.add_identity("echo-team", &control, &control);
    let echo = world.aura.identity("echo-team").unwrap().id;
    world.aura.offer_control_key(
        "echo-team",
        &bob,
        TransferMode::Identity,
        Some(&carol),
        None,
    );
    let delete = || {
        TxMessage::of(&aura_chain_sdk::aura::identity::v1::MsgDeleteIdentity {
            signer: address("bob"),
            identity_id: delta,
        })
    };
    let accept = any_of(&MsgAcceptKey {
        key: bob.to_string(),
        name: "echo-team".to_owned(),
        role: KeyRole::Control as i32,
        transfer_mode: TransferMode::Identity as i32,
        refund_address: carol.to_string(),
        ..Default::default()
    });
    let next_sequence = || Cell::new(world.node.account(&bob).unwrap().sequence);

    for denom in ["uact", "uakt"] {
        fund_hosting_with(&world, delta, denom, 7);
        fund_hosting_with(&world, echo, denom, 7);
        let (codespace, code, log) = in_the_block(&world, &signer, "bob", delete()).await;
        assert_eq!(
            (codespace.as_str(), code),
            ("identity", 12),
            "{denom}: {log}"
        );
        let (codespace, answered) = outcome(&world, &next_sequence(), accept.clone()).await;
        assert_eq!((codespace.as_str(), answered), ("identity", 25), "{denom}");
    }

    fund_hosting_with(&world, echo, "ufoo", 7);
    let (codespace, answered) = outcome(&world, &next_sequence(), accept).await;
    assert_eq!(
        (codespace.as_str(), answered),
        ("sdk", 18),
        "not blocked by ufoo"
    );

    fund_hosting_with(&world, delta, "ufoo", 7);
    by(&world, &signer, "bob", vec![delete()]).await.unwrap();
    assert_eq!(
        world.aura.identity("delta-team").unwrap().status,
        3,
        "deleted"
    );
}

/// ID-73, as `app/types/hosting_restriction.go` applies it: the refusal says `denomination not
/// accepted` and names the account and the two denominations, and it comes before the bank looks
/// at the sender's balance, so a foreign coin the sender does not hold is identity 32, not
/// `insufficient funds` (`sdk` 5), as a top-level send and inside a `MsgHostingExec`; all the
/// coins of one send are checked before one moves, so `[uakt, ufoo]` moves no `uakt`.
#[scenario]
async fn the_restriction_comes_before_the_balance_and_before_any_coin_moves() {
    let (world, signer) = grant_world();
    let hosting = x_ports::chain::identity::hosting_account(1);
    let bob = address_of_key("bob");

    // Bob holds no ufoo at all.
    let (codespace, code, log) =
        in_the_block(&world, &signer, "bob", send_to_hosting("bob", 1, "ufoo", 3)).await;
    assert_eq!((codespace.as_str(), code), ("identity", 32), "{log}");
    assert!(
        log.contains("denomination not accepted")
            && log.contains(&format!(
                "the hosting account {hosting} holds only uact and uakt, not ufoo"
            )),
        "{log}"
    );

    // The hosting account holds no ufoo either.
    let (codespace, code, log) = in_the_block(
        &world,
        &signer,
        "alice",
        hosting_exec_by("alice", 1, vec![hosted_send_of(1, "ufoo", 1)]),
    )
    .await;
    assert_eq!((codespace.as_str(), code), ("identity", 32), "{log}");
    assert!(log.contains("message 0 of the hosting account"), "{log}");

    // One send of both: nothing of it moves.
    give(&world, "bob", "ufoo", 10);
    let before = (
        held_of(&world, &bob, "uakt"),
        held_of(&world, &hosting, "uakt"),
    );
    let both = TxMessage::of(&MsgSend {
        from_address: address("bob"),
        to_address: hosting.to_string(),
        amount: vec![
            uakt(1),
            Coin {
                denom: "ufoo".to_owned(),
                amount: "1".to_owned(),
            },
        ],
    });
    let (codespace, code, log) = in_the_block(&world, &signer, "bob", both).await;
    assert_eq!((codespace.as_str(), code), ("identity", 32), "{log}");
    // The fee is the only change of bob's uakt.
    let fee = 7_500;
    assert_eq!(
        (
            held_of(&world, &bob, "uakt") + fee,
            held_of(&world, &hosting, "uakt")
        ),
        before
    );
}

/// ID-73: only the hosting account of a top-level identity is restricted: an identity in a
/// namespace has none, so a send of any denomination to the address its identifier derives
/// passes.
#[scenario]
async fn the_address_of_an_identity_in_a_namespace_is_no_hosting_account() {
    let (world, signer) = grant_world();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/ci", "acme", &bob);
    let owned = world.aura.identity("acme/ci").unwrap().id;
    give(&world, "bob", "ufoo", 10);

    by(
        &world,
        &signer,
        "bob",
        vec![send_to_hosting("bob", owned, "ufoo", 3)],
    )
    .await
    .unwrap();
    assert_eq!(
        held_of(
            &world,
            &x_ports::chain::identity::hosting_account(owned),
            "ufoo"
        ),
        3
    );
}

/// ID-73, ID-34: the hosting account of a tombstone takes no denomination, `uact` and `uakt`
/// included: `ErrIdentityDeleted` (`identity` 11), after the sender's check and before the
/// recipient's, so a foreign denomination is 11 too. An account of a live identity takes the two.
#[scenario]
async fn the_hosting_account_of_a_tombstone_takes_nothing() {
    let (world, signer) = grant_world();
    let bob = substitute_public_key("bob").address();
    world.aura.add_identity("delta-team", &bob, &bob);
    let delta = world.aura.identity("delta-team").unwrap().id;
    give(&world, "bob", "ufoo", 10);

    by(
        &world,
        &signer,
        "bob",
        vec![send_to_hosting("bob", delta, "uakt", 1)],
    )
    .await
    .unwrap();
    by(
        &world,
        &signer,
        "bob",
        vec![hosting_exec_by(
            "bob",
            delta,
            vec![hosted_send_of(delta, "uakt", 1)],
        )],
    )
    .await
    .unwrap();
    by(
        &world,
        &signer,
        "bob",
        vec![TxMessage::of(
            &aura_chain_sdk::aura::identity::v1::MsgDeleteIdentity {
                signer: address("bob"),
                identity_id: delta,
            },
        )],
    )
    .await
    .unwrap();

    for denom in ["uakt", "ufoo"] {
        let (codespace, code, log) = in_the_block(
            &world,
            &signer,
            "bob",
            send_to_hosting("bob", delta, denom, 1),
        )
        .await;
        assert_eq!(
            (codespace.as_str(), code),
            ("identity", 11),
            "{denom}: {log}"
        );
    }
}

/// ID-81 (identity v26): `expected_balance` has at most 2 denominations as a shape rule (29) and
/// only those of the hosting account, `uact` and `uakt`; the handler refuses any other with
/// `ErrInvalidTransferTerms` (29) as its first condition, before the identity is looked up
/// (`ErrIdentityNotFound`, 2); `expected_funds` stays at 8 denominations.
#[scenario]
async fn the_expected_balance_is_in_the_two_denominations_of_the_hosting_account() {
    let world = ExampleWorld::new();
    let sequence = Cell::new(0);
    let one = |denom: &str| Coin {
        denom: denom.to_owned(),
        amount: "1".to_owned(),
    };
    let alice = substitute_public_key("alice").address();
    // The name is of no identity: what passes the first condition is `identity not found`.
    let accept = |balance: Vec<Coin>, funds: Vec<Coin>| {
        any_of(&MsgAcceptKey {
            key: substitute_public_key("bob").address().to_string(),
            name: "nobody-team".to_owned(),
            role: KeyRole::Control as i32,
            transfer_mode: TransferMode::Whole as i32,
            refund_address: alice.to_string(),
            price: price("5"),
            expected_balance: balance,
            expected_funds: funds,
        })
    };
    let eight: Vec<Coin> = (0..8).map(|n| one(&format!("den{n}"))).collect();
    let nine: Vec<Coin> = (0..9).map(|n| one(&format!("den{n}"))).collect();

    // Where the refusal happens: a shape refusal (`ValidateBasic`) is the check's, the fee is not
    // taken and the sequence stays; a refusal of the handler is the block's, after the check
    // passed, so the sequence moves.
    for (case, message, code, in_the_block) in [
        (
            "3 denominations",
            accept(vec![one("uact"), one("uakt"), one("ufoo")], vec![]),
            29,
            false,
        ),
        (
            "another denomination",
            accept(vec![one("ufoo")], vec![]),
            29,
            true,
        ),
        (
            "one of the two and another",
            accept(vec![one("uakt"), one("ufoo")], vec![]),
            29,
            true,
        ),
        (
            "the two",
            accept(vec![one("uact"), one("uakt")], vec![]),
            2,
            true,
        ),
        ("one of the two", accept(vec![one("uakt")], vec![]), 2, true),
        ("no condition", accept(vec![], vec![]), 2, true),
        ("8 denominations of funds", accept(vec![], eight), 2, true),
        ("9 denominations of funds", accept(vec![], nine), 29, false),
    ] {
        let before = sequence.get();
        let (codespace, answered) = outcome(&world, &sequence, message).await;
        assert_eq!((codespace.as_str(), answered), ("identity", code), "{case}");
        assert_eq!(
            sequence.get() > before,
            in_the_block,
            "{case}: where it is refused"
        );
    }
}

/// D3: a top-level `MsgHostingExec` that carries a `MsgExec` is refused by the ante handler, at
/// `check_tx`, with `ErrInvalidHostingMsg` (identity 26): a container is not on the closed list
/// of the hosting account, and the walk of the decorator does not unpack it.
#[scenario]
async fn a_hosting_exec_with_a_msg_exec_inside_is_refused_at_check_tx() {
    let world = ExampleWorld::new();
    let inner = any_of(&MsgExec {
        grantee: address("bob"),
        msgs: vec![send_one("alice", "bob")],
    });
    let hosting = any_of(&MsgHostingExec {
        signer: address("alice"),
        identity_id: 1,
        msgs: vec![inner],
    });
    let alice = TxOf {
        signer: "alice",
        account_number: 7,
        sequence: 3,
        fee: "3750",
        gas_limit: 300_000,
    };

    let checked = broadcast(&world, &tx_bytes(&alice, vec![hosting], true).await);

    assert_eq!(
        (checked["codespace"].clone(), checked["code"].clone()),
        (json!("identity"), json!(26)),
        "{checked}"
    );
}

/// A response that no module runs inside a `MsgHostingExec` cannot be made unreadable or empty:
/// a test that asks for it has the wrong type, and the substitute refuses and says so.
#[scenario]
async fn garbling_the_response_of_a_message_no_module_hosts_is_refused() {
    let world = ExampleWorld::new();

    let refusal = world.aura.garble_hosted_response::<MsgSend>().unwrap_err();

    assert_eq!(
        refusal.to_string(),
        "no module runs /cosmos.bank.v1beta1.MsgSend inside a MsgHostingExec"
    );
}

#[scenario]
async fn emptying_the_response_of_a_message_no_module_hosts_is_refused() {
    let world = ExampleWorld::new();

    let refusal = world.aura.empty_hosted_response::<MsgSend>().unwrap_err();

    assert_eq!(
        refusal.to_string(),
        "no module runs /cosmos.bank.v1beta1.MsgSend inside a MsgHostingExec"
    );
}

/// What a send of 1 uakt from `bob` to `alice` through the chain port gives; what the node holds
/// afterwards is in the world.
async fn bob_sends_one_to_alice(world: &ExampleWorld) -> Result<Submitted, ChainError> {
    let signer = Rc::new(SubstituteSigner::with_keys(&["alice", "bob"]));
    let send = TxMessage::of(&MsgSend {
        from_address: address("bob"),
        to_address: address("alice"),
        amount: vec![uakt(1)],
    });

    by(world, &signer, "bob", vec![send]).await
}

/// The balances of `alice` and `bob` and the sequence of `bob`, what a send changes.
fn bob_and_alice(world: &ExampleWorld) -> (u128, u128, u64) {
    let uakt_of = |key: &str| {
        world
            .node
            .account(&substitute_public_key(key).address())
            .unwrap()
            .balances
            .iter()
            .find(|(denom, _)| denom == "uakt")
            .map_or(0, |(_, amount)| *amount)
    };
    let sequence = world
        .node
        .account(&substitute_public_key("bob").address())
        .unwrap()
        .sequence;

    (uakt_of("alice"), uakt_of("bob"), sequence)
}

/// The state of a world after a send no fault touched: what every fault leaves.
async fn state_after_a_send_without_a_fault() -> (u128, u128, u64, u64) {
    let world = ExampleWorld::new();
    bob_sends_one_to_alice(&world).await.unwrap();
    let (alice, bob, sequence) = bob_and_alice(&world);

    (alice, bob, sequence, world.node.height())
}

/// The state a fault left, to compare with [`state_after_a_send_without_a_fault`].
fn state_of(world: &ExampleWorld) -> (u128, u128, u64, u64) {
    let (alice, bob, sequence) = bob_and_alice(world);

    (alice, bob, sequence, world.node.height())
}

/// The error of a send whose outcome the port does not know: the failure's code, whether a block
/// took the transaction as far as the port can tell, and the hash.
fn unknown_outcome(sent: Result<Submitted, ChainError>) -> (String, bool, String) {
    match sent {
        Err(ChainError::OutcomeUnknown {
            hash,
            failure,
            included,
        }) => (failure.code, included, hash),
        other => panic!("an outcome the port does not know was expected, got {other:?}"),
    }
}

#[scenario]
async fn an_unreadable_answer_to_a_broadcast_leaves_the_transaction_in_its_block() {
    let world = ExampleWorld::new();
    world
        .node
        .arm_fault(FaultCall::BroadcastTxSync, 1, Fault::UnreadableAnswer);

    let (code, included, hash) = unknown_outcome(bob_sends_one_to_alice(&world).await);

    // The port sent it and cannot read what came back, so it does not know; the block has it.
    assert_eq!(code, "node_call_failed");
    assert!(!included, "the port cannot tell");
    assert_eq!(hash.len(), 64);
    assert_eq!(
        state_of(&world),
        state_after_a_send_without_a_fault().await,
        "the node wrote what it writes without the fault"
    );
    assert_eq!(world.node.faults_armed(), 0, "the fault fired once");
}

#[scenario]
async fn a_cut_after_a_broadcast_leaves_the_transaction_in_its_block() {
    let world = ExampleWorld::new();
    world
        .node
        .arm_fault(FaultCall::BroadcastTxSync, 1, Fault::CutAfterSending);

    let (code, included, hash) = unknown_outcome(bob_sends_one_to_alice(&world).await);

    assert_eq!(code, "request_failed");
    assert!(!included, "the port cannot tell");
    assert_eq!(hash.len(), 64);
    assert_eq!(
        state_of(&world),
        state_after_a_send_without_a_fault().await,
        "the node took the transaction into its block before the connection broke"
    );
    assert_eq!(world.node.faults_armed(), 0);
}

#[scenario]
async fn an_unreadable_answer_to_one_look_at_a_landed_transaction_is_waited_out() {
    let world = ExampleWorld::new();
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::UnreadableAnswer);

    let submitted = bob_sends_one_to_alice(&world)
        .await
        .expect("the wait for the block rides out a look whose answer cannot be read");

    // The first look found the transaction and could not read the answer, the second read it.
    assert_eq!(submitted.height, world.node.height());
    assert_eq!(state_of(&world), state_after_a_send_without_a_fault().await);
    assert_eq!(world.node.faults_armed(), 0);
}

/// One look at the transaction of `hash` (the bytes of the hash), as the answer's body.
fn look_at(world: &ExampleWorld, hash: &[u8]) -> Vec<u8> {
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tx",
        "params": {"hash": BASE64.encode(hash)},
    });
    let answer = world.node.answer(&ReceivedCall {
        method: "POST".to_owned(),
        address: "http://localhost:26657".to_owned(),
        content_type: "application/json".to_owned(),
        headers: Vec::new(),
        body: serde_json::to_vec(&body).unwrap(),
        changing: false,
        tls_roots: None,
    });
    let ServerAnswer::Answer(HttpAnswer { body, .. }) = answer else {
        panic!("the node did not answer tx");
    };

    body
}

#[scenario]
async fn a_fault_at_the_look_counts_only_the_looks_that_find_the_transaction() {
    let world = ExampleWorld::new();
    // The first look finds nothing: no block took the transaction yet.
    world.node.set_looks_before_inclusion(1);
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::HeightBeyondSafeInteger);
    let sent = broadcast(
        &world,
        &tx_bytes(&bobs("3750", 150_000), vec![send_one("bob", "alice")], true).await,
    );
    let hash = hex::decode(sent["hash"].as_str().unwrap()).unwrap();

    let first = serde_json::from_slice::<Value>(&look_at(&world, &hash)).unwrap();
    let second = serde_json::from_slice::<Value>(&look_at(&world, &hash)).unwrap();

    assert!(
        first["error"]["data"]
            .as_str()
            .unwrap()
            .contains("not found"),
        "a look that finds nothing is no call the fault counts: {first}"
    );
    assert_eq!(
        second["result"]["height"],
        json!(UNSHOWABLE_HEIGHT.to_string())
    );
    assert_eq!(world.node.faults_armed(), 0);
}

#[scenario]
async fn a_height_past_the_safe_integers_is_read_by_the_port_and_cannot_be_shown() {
    let world = ExampleWorld::new();
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::HeightBeyondSafeInteger);

    let submitted = bob_sends_one_to_alice(&world)
        .await
        .expect("the transaction landed and the answer reads");

    assert_eq!(submitted.height, UNSHOWABLE_HEIGHT);
    let unshowable = submitted.transaction().unwrap_err();
    assert_eq!(unshowable.code, "node_answer_unreadable");
    assert_eq!(state_of(&world), state_after_a_send_without_a_fault().await);
}

#[scenario]
async fn a_fault_hits_the_call_it_is_armed_for_once_and_then_it_is_gone() {
    let world = ExampleWorld::new();
    let bob_signs = |sequence: u64| TxOf {
        sequence,
        ..bobs("3750", 150_000)
    };
    // The second look at a transaction is the one that gets the fault.
    world
        .node
        .arm_fault(FaultCall::Tx, 2, Fault::UnreadableAnswer);
    let first = broadcast(
        &world,
        &tx_bytes(&bob_signs(0), vec![send_one("bob", "alice")], true).await,
    );
    let hash = hex::decode(first["hash"].as_str().unwrap()).unwrap();
    let look = |world: &ExampleWorld| {
        let body = json!({
            "jsonrpc": "2.0", "id": 1, "method": "tx",
            "params": {"hash": BASE64.encode(&hash)},
        });
        let answer = world.node.answer(&ReceivedCall {
            method: "POST".to_owned(),
            address: "http://localhost:26657".to_owned(),
            content_type: "application/json".to_owned(),
            headers: Vec::new(),
            body: serde_json::to_vec(&body).unwrap(),
            changing: false,
            tls_roots: None,
        });
        let ServerAnswer::Answer(HttpAnswer { body, .. }) = answer else {
            panic!("the node did not answer tx");
        };
        body
    };

    let looks = [look(&world), look(&world), look(&world)];

    assert!(
        serde_json::from_slice::<Value>(&looks[0]).unwrap()["result"]["tx_result"]["code"] == 0,
        "the first look is as usual"
    );
    assert_eq!(
        looks[1], UNREADABLE_ANSWER,
        "the second look gets the fault"
    );
    assert_eq!(looks[2], looks[0], "the fault is gone at the third");
    assert_eq!(world.node.faults_armed(), 0);
}

#[scenario]
async fn no_fault_fires_unless_a_test_armed_it() {
    let world = ExampleWorld::new();

    let submitted = bob_sends_one_to_alice(&world).await.unwrap();

    assert_eq!(world.node.faults_armed(), 0);
    assert_eq!(submitted.transaction().unwrap().hash, submitted.hash);
}

#[scenario]
async fn a_cut_at_a_look_for_a_transaction_is_tried_again_by_the_port() {
    let world = ExampleWorld::new();
    world
        .node
        .arm_fault(FaultCall::Tx, 1, Fault::CutAfterSending);

    let submitted = bob_sends_one_to_alice(&world).await;

    assert!(
        submitted.is_ok(),
        "a read the connection cut is tried again: {submitted:?}"
    );
    assert_eq!(state_of(&world), state_after_a_send_without_a_fault().await);
}
