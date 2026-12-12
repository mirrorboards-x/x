//! The signers of a transaction (x-spec, decisions X-28 and X-29) on the substitute simple ports:
//! a transaction of several keys, signed by each over its own `SignDoc` in the order of the list,
//! the rules of the list, and a delegated key's transaction, wrapped in its `MsgExec` with the fee
//! granted by the key it acts for, after the checks of its scope and of its grants on the chain,
//! which refuse with `approval_out_of_scope` before anything is simulated. Natively and as WASM:
//! `bin/test-scenarios.sh framework/x-ports signers`.

use std::rc::Rc;
use std::time::Duration;

use async_trait::async_trait;
use aura_chain_sdk::aura::budget::v1::{
    MsgAttach, MsgDeleteRootBudget, MsgDetach, MsgSetBudget, MsgUnfreezeBudget,
};
use aura_chain_sdk::aura::deployment::v1::DeploymentId;
use aura_chain_sdk::aura::deployment::v1beta4::MsgCloseDeployment;
use aura_chain_sdk::aura::identity::v1::{
    DelegationKind, HostingExecAuthorization, MsgBulkRevokeDelegations, MsgHostingExec,
    MsgRevokeDelegation, MsgSetEncryptionKey,
};
use aura_chain_sdk::aura::xs3::v1::{MsgAddWrappedKeys, MsgRotateBucketKey, OwnerEpochKey};
use aura_chain_sdk::cosmos::authz::v1beta1::{GenericAuthorization, Grant, MsgExec, MsgGrant};
use aura_chain_sdk::cosmos::bank::v1beta1::{MsgSend, MsgSendResponse};
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use aura_chain_sdk::cosmos::feegrant::v1beta1::{
    AllowedMsgAllowance, BasicAllowance, MsgGrantAllowance, QueryAllowanceRequest,
};
use aura_chain_sdk::cosmos::tx::v1beta1::{AuthInfo, TxBody, TxRaw};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use pbjson_types::{Any, Timestamp};
use prost::{Message, Name};
use serde_json::Value;
use x_core::network::LOCALNET;
use x_core::{
    CallContext, CallContextOptions, Cancellation, Delegated, Delegation, Failure, KeyLabel,
    NamedKey, Network,
};
use x_ports::chain::delegation::{OUTSIDE_AUTHZ, is_outside_authz};
use x_ports::chain::grants::ALLOWANCE;
use x_ports::chain::{ChainError, TxMessage};
use x_ports::port_set::{CallBinding, CallLife, CallPorts, PortSet, SimplePorts};
use x_ports::signer::{Approval, Approved, KeyInfo, Signer, SignerRead};
use x_ports_substitute::chain_node::NodeAccount;
use x_ports_substitute::clock::START_SECONDS;
use x_ports_substitute::signer::substitute_public_key;
use x_ports_substitute::{ExampleWorld, SubstituteNode, SubstituteSigner};
use x_scenario::scenario;

/// The delegated key of the scenarios, of the identity `acme`, whose active key is `alice`.
const DEPLOY: &str = "deploy";

/// The allowance `alice` gives `deploy` in the scenarios.
const SPEND_LIMIT: u128 = 1_000_000;

fn label(text: &str) -> KeyLabel {
    KeyLabel::parse(text).unwrap()
}

fn address_of(key: &str) -> String {
    substitute_public_key(key).address().to_string()
}

/// The scope of `deploy`: `MsgSend` of the identity `acme`.
fn scope() -> Delegation {
    Delegation {
        identity: "acme".to_owned(),
        messages: vec![MsgSend::type_url()],
        hosting_exec_messages: Vec::new(),
    }
}

/// The test key `text` as a call names it; `deploy` as a delegated key acting for `alice`.
fn named(text: &str) -> NamedKey {
    let delegated = (text == DEPLOY).then(|| Delegated {
        delegation: scope(),
        acts_for: substitute_public_key("alice").address(),
    });

    NamedKey {
        label: label(text),
        public_key: substitute_public_key(text),
        delegated,
    }
}

/// The world of the examples with `carol` (account 9, 25000000 uakt) and `deploy`, which has no
/// account until a grant creates it, and their signer.
fn world() -> (ExampleWorld, Rc<SubstituteSigner>) {
    let world = ExampleWorld::new();
    world.node.set_account(
        &substitute_public_key("carol").address(),
        NodeAccount::base(9, 0, vec![("uakt".to_owned(), 25_000_000)]),
    );
    let signer = Rc::new(
        SubstituteSigner::with_keys(&["alice", "bob", "carol"]).delegating(DEPLOY, scope()),
    );

    (world, signer)
}

/// One call on the localnet whose context names the test keys `labels`, on `signer`.
struct Call {
    ports: CallPorts,
    context: Rc<CallContext>,
    _life: CallLife,
}

fn call_with(world: &ExampleWorld, signer: Rc<dyn Signer>, labels: &[&str]) -> Call {
    call_naming(
        world,
        signer,
        labels.iter().map(|text| named(text)).collect(),
    )
}

/// One call on the localnet whose context names `named_keys`, on `signer`.
fn call_naming(world: &ExampleWorld, signer: Rc<dyn Signer>, named_keys: Vec<NamedKey>) -> Call {
    let context = Rc::new(CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys,
        cancellation: Cancellation::new(),
    }));
    let port_set = PortSet::new(SimplePorts {
        signer,
        ..world.simple_ports()
    });
    let (ports, life) = port_set.for_call(CallBinding {
        network: Network::built_in(LOCALNET),
        context: context.clone(),
    });

    Call {
        ports,
        context,
        _life: life,
    }
}

fn coin(amount: u128) -> ChainCoin {
    ChainCoin {
        denom: "uakt".to_owned(),
        amount: amount.to_string(),
    }
}

/// A `MsgSend` of 1 uakt from the test key `from` to the test key `to`.
fn send_one(from: &str, to: &str) -> TxMessage {
    TxMessage::of(&MsgSend {
        from_address: address_of(from),
        to_address: address_of(to),
        amount: vec![coin(1)],
    })
}

fn any_of<M: Message + Name>(message: &M) -> Any {
    Any {
        type_url: M::type_url(),
        value: message.encode_to_vec().into(),
    }
}

/// `alice`'s grant of `MsgSend` to `deploy`, until `until` or until revoked.
fn grant_of_send(until: Option<Timestamp>) -> TxMessage {
    TxMessage::of(&MsgGrant {
        granter: address_of("alice"),
        grantee: address_of(DEPLOY),
        grant: Some(Grant {
            authorization: Some(any_of(&GenericAuthorization {
                msg: MsgSend::type_url(),
            })),
            expiration: until,
        }),
    })
}

/// `alice`'s fee allowance to `deploy`: [`SPEND_LIMIT`] uakt for `MsgExec` only.
fn allowance_for_exec() -> TxMessage {
    let basic = BasicAllowance {
        spend_limit: vec![coin(SPEND_LIMIT)],
        expiration: None,
    };

    TxMessage::of(&MsgGrantAllowance {
        granter: address_of("alice"),
        grantee: address_of(DEPLOY),
        allowance: Some(any_of(&AllowedMsgAllowance {
            allowance: Some(any_of(&basic)),
            allowed_messages: vec![MsgExec::type_url()],
        })),
    })
}

/// Signs and sends `messages` by `signers` at the gas of their simulation.
async fn sent(
    call: &Call,
    signers: &[&str],
    messages: Vec<TxMessage>,
) -> Result<x_ports::chain::Submitted, ChainError> {
    let labels: Vec<KeyLabel> = signers.iter().map(|text| label(text)).collect();
    let estimate = call
        .ports
        .chain
        .reading()
        .estimate(&labels, &messages)
        .await?;

    call.ports.chain.submit(&labels, messages, &estimate).await
}

/// `alice` grants `deploy` `MsgSend` until `until` and a fee allowance for `MsgExec`.
async fn alice_grants(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    until: Option<Timestamp>,
) {
    let call = call_with(world, signer.clone(), &["alice"]);

    sent(
        &call,
        &["alice"],
        vec![grant_of_send(until), allowance_for_exec()],
    )
    .await
    .unwrap();
}

/// The balance in uakt of the test key `key` on the node.
fn balance_of(node: &SubstituteNode, key: &str) -> u128 {
    node.account(&substitute_public_key(key).address())
        .map(|account| {
            account
                .balances
                .iter()
                .find(|(denom, _)| denom == "uakt")
                .map_or(0, |(_, amount)| *amount)
        })
        .unwrap_or(0)
}

/// The transactions broadcast to the node and the simulations asked of it, as their `TxRaw`s.
fn tx_raws(world: &ExampleWorld) -> (Vec<TxRaw>, usize) {
    let mut broadcast = Vec::new();
    let mut simulations = 0;
    for call in world.network.calls() {
        let body: Value = serde_json::from_slice(&call.body).unwrap_or(Value::Null);
        if body["method"] == "broadcast_tx_sync" {
            let tx = BASE64
                .decode(body["params"]["tx"].as_str().unwrap())
                .unwrap();
            broadcast.push(TxRaw::decode(tx.as_slice()).unwrap());
        }
        if body["params"]["path"] == "/cosmos.tx.v1beta1.Service/Simulate" {
            simulations += 1;
        }
    }

    (broadcast, simulations)
}

/// A transaction of three keys is one transaction: its auth info names each key in the list's
/// order, the first pays the fee, every signature is checked by the node over its own `SignDoc`,
/// and every key's sequence moves on.
#[scenario]
async fn a_transaction_of_three_signers_is_signed_by_each_in_their_order() {
    let (world, signer) = world();
    let call = call_with(&world, signer, &["alice", "bob", "carol"]);
    let fee_before = balance_of(&world.node, "carol");

    let submitted = sent(
        &call,
        &["carol", "alice", "bob"],
        vec![
            send_one("carol", "alice"),
            send_one("alice", "bob"),
            send_one("bob", "carol"),
        ],
    )
    .await
    .unwrap();

    let (broadcast, _) = tx_raws(&world);
    let auth_info = AuthInfo::decode(broadcast[0].auth_info_bytes.as_ref()).unwrap();
    let sequences: Vec<u64> = auth_info
        .signer_infos
        .iter()
        .map(|info| info.sequence)
        .collect();
    assert_eq!(sequences, [0, 3, 0]);
    assert_eq!(broadcast[0].signatures.len(), 3);
    let fee: u128 = submitted.fee.amount.as_str().parse().unwrap();
    assert_eq!(balance_of(&world.node, "carol"), fee_before - fee);
    for (key, sequence) in [("carol", 1), ("alice", 4), ("bob", 1)] {
        let account = world.node.account(&substitute_public_key(key).address());
        assert_eq!(account.unwrap().sequence, sequence, "{key}");
    }
    assert_eq!(call.context.effects().len(), 2);
}

/// The list of signers must be the messages' signers in their order: the chain takes the i-th
/// signer info as the i-th signer's (`GetSigners`, each once). The port cannot read a message's
/// signer, so a router builds the list so. A list out of that order passes the simulation, which
/// compares no public key with its signer's address, when the sequences happen to agree, and
/// `check_tx` refuses it with `invalid pubkey`; nothing is in a block.
#[scenario]
async fn signers_out_of_the_messages_order_pass_the_simulation_and_check_tx_refuses_them() {
    let (world, signer) = world();
    let call = call_with(&world, signer, &["bob", "carol"]);
    let messages = vec![send_one("carol", "alice"), send_one("bob", "carol")];
    let labels = [label("bob"), label("carol")];

    let estimate = call
        .ports
        .chain
        .reading()
        .estimate(&labels, &messages)
        .await
        .unwrap();
    let submitted = call.ports.chain.submit(&labels, messages, &estimate).await;

    let Err(ChainError::Refused(refusal)) = submitted else {
        panic!("the signers out of order gave {submitted:?}");
    };
    assert_eq!((refusal.codespace.as_str(), refusal.code), ("sdk", 8));
    assert!(
        refusal.log.contains(&format!(
            "pubKey does not match signer address {} with signer index: 0",
            address_of("carol")
        )),
        "{}",
        refusal.log
    );
    for key in ["bob", "carol"] {
        let account = world.node.account(&substitute_public_key(key).address());
        assert_eq!(account.unwrap().sequence, 0, "{key}");
    }
}

/// The list of signers names at least one key, no key twice, under one label or two, and only
/// keys the call names; a signer without an account is `account_not_found`. Nothing is simulated
/// or sent.
#[scenario]
async fn a_list_of_signers_names_each_key_the_call_names_once() {
    let (world, signer) = world();
    let call = call_with(&world, signer.clone(), &["alice", "bob", "carol"]);
    let cases: [(&[&str], &str); 3] = [
        (&[], "signers_invalid"),
        (&["alice", "bob", "alice"], "signers_invalid"),
        (&["alice", "dave"], "key_not_named"),
    ];
    for (signers, code) in cases {
        let labels: Vec<KeyLabel> = signers.iter().map(|text| label(text)).collect();
        let estimated = call
            .ports
            .chain
            .reading()
            .estimate(&labels, &[send_one("alice", "bob")])
            .await;

        let Err(ChainError::Failed(failure)) = estimated else {
            panic!("{signers:?} gave {estimated:?}");
        };
        assert_eq!(failure.code, code, "{signers:?}");
    }
    let alice_again = NamedKey {
        label: label("alice-again"),
        ..named("alice")
    };
    let one_key_twice = call_naming(&world, signer.clone(), vec![named("alice"), alice_again]);
    let estimated = one_key_twice
        .ports
        .chain
        .reading()
        .estimate(
            &[label("alice"), label("alice-again")],
            &[send_one("alice", "bob")],
        )
        .await;
    let Err(ChainError::Failed(failure)) = estimated else {
        panic!("two labels of one key gave {estimated:?}");
    };
    assert_eq!(failure.code, "signers_invalid");
    assert!(
        failure.message.contains("as `alice` and as `alice-again`"),
        "{}",
        failure.message
    );
    assert!(world.network.calls().is_empty());

    let nobody = call_with(
        &world,
        Rc::new(SubstituteSigner::with_keys(&["alice", "erin"])),
        &["alice", "erin"],
    );
    let estimated = nobody
        .ports
        .chain
        .reading()
        .estimate(
            &[label("alice"), label("erin")],
            &[send_one("alice", "bob")],
        )
        .await;
    let Err(ChainError::Failed(failure)) = estimated else {
        panic!("a signer without an account gave {estimated:?}");
    };
    assert_eq!(failure.code, "account_not_found");
    assert!(
        failure.message.contains(&address_of("erin")),
        "{}",
        failure.message
    );
}

/// A signer that answers its signatures in another order than the list's.
struct AnswersReversed(Rc<SubstituteSigner>);

#[async_trait(?Send)]
impl SignerRead for AnswersReversed {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        self.0.keys().await
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        self.0.key(label).await
    }
}

#[async_trait(?Send)]
impl Signer for AnswersReversed {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        let mut approved = self.0.approve(approval).await?;
        approved.signatures.reverse();

        Ok(approved)
    }

    async fn open_bucket_keys(
        &self,
        opening: &x_ports::signer::BucketOpening,
    ) -> Result<x_ports::signer::OpenedAnswer, x_core::Failure> {
        self.0.open_bucket_keys(opening).await
    }
}

/// An answer of the signer without a signature of each key in the list's order is
/// `signatures_mismatched`, and nothing is broadcast.
#[scenario]
async fn signatures_out_of_the_list_s_order_are_signatures_mismatched() {
    let (world, signer) = world();
    let call = call_with(&world, Rc::new(AnswersReversed(signer)), &["alice", "bob"]);

    let submitted = sent(
        &call,
        &["alice", "bob"],
        vec![send_one("alice", "bob"), send_one("bob", "alice")],
    )
    .await;

    let Err(ChainError::Failed(failure)) = submitted else {
        panic!("signatures out of order gave {submitted:?}");
    };
    assert_eq!(failure.code, "signatures_mismatched");
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

/// A delegated key's messages, built from the address of the key it acts for, go into one
/// `MsgExec` of which it is the grantee, alone as the signer, with `fee.granter` the key it acts
/// for and no `fee.payer`. The node runs them as that key's, under its grant, and takes the fee
/// from that key's account through its allowance to the delegated key, which shrinks by it; the
/// delegated key pays nothing. The response of each message is readable as its type.
#[scenario]
async fn a_delegated_key_wraps_its_messages_in_msg_exec_and_the_allowance_pays_its_fee() {
    let (world, signer) = world();
    alice_grants(&world, &signer, None).await;
    let alice_before = balance_of(&world.node, "alice");
    let bob_before = balance_of(&world.node, "bob");
    let call = call_with(&world, signer, &[DEPLOY]);

    let submitted = sent(&call, &[DEPLOY], vec![send_one("alice", "bob")])
        .await
        .unwrap();

    let (broadcast, _) = tx_raws(&world);
    let delegated = broadcast.last().unwrap();
    let body = TxBody::decode(delegated.body_bytes.as_ref()).unwrap();
    let auth_info = AuthInfo::decode(delegated.auth_info_bytes.as_ref()).unwrap();
    let [exec] = body.messages.as_slice() else {
        panic!("the body holds {:?}", body.messages);
    };
    let exec = MsgExec::decode(exec.value.as_ref()).unwrap();
    assert_eq!(exec.grantee, address_of(DEPLOY));
    assert_eq!(exec.msgs, [send_one("alice", "bob").as_any().clone()]);
    let fee = auth_info.fee.unwrap();
    assert_eq!(fee.granter, address_of("alice"));
    assert!(fee.payer.is_empty());
    assert_eq!(auth_info.signer_infos.len(), 1);

    let paid: u128 = submitted.fee.amount.as_str().parse().unwrap();
    assert_eq!(balance_of(&world.node, "alice"), alice_before - paid - 1);
    assert_eq!(balance_of(&world.node, "bob"), bob_before + 1);
    assert_eq!(balance_of(&world.node, DEPLOY), 0);
    let _: MsgSendResponse = submitted.response(0).unwrap();
    let allowance = call
        .ports
        .chain
        .reading()
        .query(
            ALLOWANCE,
            &QueryAllowanceRequest {
                granter: address_of("alice"),
                grantee: address_of(DEPLOY),
            },
        )
        .await
        .unwrap()
        .allowance
        .unwrap()
        .allowance
        .unwrap();
    let allowed = AllowedMsgAllowance::decode(allowance.value.as_ref()).unwrap();
    let basic = BasicAllowance::decode(allowed.allowance.unwrap().value.as_ref()).unwrap();
    assert_eq!(basic.spend_limit, [coin(SPEND_LIMIT - paid)]);
}

/// The list of ID-67 as the delegated key's transaction reads it: the messages that are outside
/// `authz` whatever they carry, `MsgRevokeDelegation` only with `kind` `SERVICE` or `CI`
/// (ID-58), and `MsgRotateBucketKey` only with a non-empty `owner_key` (XS-55).
#[scenario]
async fn id_67_reads_the_kind_of_a_delegation_revoke_and_the_owner_key_of_a_bucket_rotation() {
    let revoke = |kind: DelegationKind| {
        any_of(&MsgRevokeDelegation {
            signer: address_of("alice"),
            key: vec![1; 33].into(),
            kind: kind as i32,
        })
    };
    let rotate = |owner_key: Option<OwnerEpochKey>| {
        any_of(&MsgRotateBucketKey {
            signer: address_of("alice"),
            bucket_id: 1,
            expected_epoch: 1,
            owner_key,
        })
    };
    let owner_key = OwnerEpochKey {
        key_check: vec![7; 32].into(),
        ..Default::default()
    };

    let outside = [
        revoke(DelegationKind::Service),
        revoke(DelegationKind::Ci),
        rotate(Some(owner_key)),
        // Go reads a present owner_key, `22 00` on the wire, as non-nil, however empty.
        rotate(Some(OwnerEpochKey::default())),
        any_of(&MsgSetEncryptionKey {
            signer: address_of("alice"),
            ..Default::default()
        }),
        any_of(&MsgBulkRevokeDelegations {
            signer: address_of("alice"),
        }),
    ];
    let inside = [
        revoke(DelegationKind::Job),
        revoke(DelegationKind::Client),
        revoke(DelegationKind::Unspecified),
        rotate(None),
        send_one("alice", "bob").as_any().clone(),
    ];

    let outside_by_type = [
        MsgSetEncryptionKey::type_url(),
        MsgBulkRevokeDelegations::type_url(),
        MsgAddWrappedKeys::type_url(),
        MsgSetBudget::type_url(),
        MsgUnfreezeBudget::type_url(),
        MsgDeleteRootBudget::type_url(),
        MsgAttach::type_url(),
        MsgDetach::type_url(),
    ];
    assert_eq!(
        OUTSIDE_AUTHZ.len(),
        outside_by_type.len(),
        "the list and the SDK's names agree"
    );
    for message in &outside {
        assert!(is_outside_authz(message), "{}", message.type_url);
    }
    for message in &inside {
        assert!(!is_outside_authz(message), "{}", message.type_url);
    }
    let unreadable = Any {
        type_url: MsgRevokeDelegation::type_url(),
        value: vec![0xff].into(),
    };
    assert!(
        is_outside_authz(&unreadable),
        "a message of the list that cannot be read stays outside"
    );
    let unreadable_rotation = Any {
        type_url: MsgRotateBucketKey::type_url(),
        value: vec![0xff].into(),
    };
    assert!(is_outside_authz(&unreadable_rotation));
    for listed in OUTSIDE_AUTHZ {
        assert!(
            outside_by_type.iter().any(|name| name == listed),
            "{listed} is no type of aura-chain-sdk"
        );
    }
}

/// Every refusal of a delegated key's transaction is `approval_out_of_scope` before anything is
/// simulated: among several signers, a message of ID-67, a type outside its scope, no grant on
/// the chain, and a grant whose expiration passed by the host's clock, though not yet by the
/// chain's.
#[scenario]
async fn a_delegated_key_s_transaction_outside_its_scope_or_grants_is_refused_before_simulation() {
    let (world, signer) = world();
    let wider = Rc::new(SubstituteSigner::with_keys(&["alice", "bob"]).delegating(
        DEPLOY,
        Delegation {
            messages: vec![MsgSend::type_url(), MsgSetEncryptionKey::type_url()],
            ..scope()
        },
    ));
    let refused = |outcome: Result<x_ports::chain::Submitted, ChainError>, case: &str| {
        let Err(ChainError::Failed(failure)) = outcome else {
            panic!("{case} gave {outcome:?}");
        };
        assert_eq!(failure.code, "approval_out_of_scope", "{case}");
        failure.message
    };
    let no_simulation = |case: &str| {
        let (broadcast, simulations) = tx_raws(&world);
        assert_eq!(
            (broadcast.len(), simulations),
            (1, 1),
            "only alice's grants: {case}"
        );
    };

    let call = call_with(&world, signer.clone(), &[DEPLOY]);
    let message = refused(
        sent(&call, &[DEPLOY], vec![send_one("alice", "bob")]).await,
        "no grant",
    );
    assert!(message.contains("granted it no"), "{message}");

    alice_grants(&world, &signer, None).await;
    let several = call_with(&world, signer.clone(), &[DEPLOY, "bob"]);
    refused(
        sent(&several, &[DEPLOY, "bob"], vec![send_one("alice", "bob")]).await,
        "among several signers",
    );
    no_simulation("among several signers");
    let message = refused(
        sent(
            &call,
            &[DEPLOY],
            vec![
                send_one("bob", "alice"),
                TxMessage::of(&MsgGrant::default()),
            ],
        )
        .await,
        "a type outside the scope",
    );
    assert!(message.contains("outside its scope"), "{message}");
    let id_67 = call_with(&world, wider, &[DEPLOY]);
    let message = refused(
        sent(
            &id_67,
            &[DEPLOY],
            vec![TxMessage::of(&MsgSetEncryptionKey {
                signer: address_of("alice"),
                ..Default::default()
            })],
        )
        .await,
        "a message of ID-67",
    );
    assert!(message.contains("ID-67"), "{message}");
    no_simulation("the scope");

    let until = Timestamp {
        seconds: START_SECONDS + 600,
        nanos: 0,
    };
    let renewed = call_with(&world, signer.clone(), &["alice"]);
    sent(&renewed, &["alice"], vec![grant_of_send(Some(until))])
        .await
        .unwrap();
    world.clock.advance(Duration::from_secs(600));
    let expired = call_with(&world, signer, &[DEPLOY]);
    let message = refused(
        sent(&expired, &[DEPLOY], vec![send_one("alice", "bob")]).await,
        "an expired grant",
    );
    assert!(message.contains("expired at"), "{message}");
    let (broadcast, simulations) = tx_raws(&world);
    assert_eq!(broadcast.len(), 2, "only alice's grants were broadcast");
    assert_eq!(simulations, 2, "only alice's grants were simulated");
}

/// A delegated key's message that carries other messages, a `MsgExec` inside its `MsgExec`, is
/// `approval_out_of_scope` even with `MsgExec` in its scope, and a message of ID-67 is refused at
/// any depth, before anything is simulated.
#[scenario]
async fn a_delegated_key_s_message_that_carries_messages_is_refused_and_id_67_at_any_depth() {
    let (world, signer) = world();
    alice_grants(&world, &signer, None).await;
    let wider = Rc::new(SubstituteSigner::with_keys(&["alice", "bob"]).delegating(
        DEPLOY,
        Delegation {
            messages: vec![MsgSend::type_url(), MsgExec::type_url()],
            ..scope()
        },
    ));
    let call = call_with(&world, wider, &[DEPLOY]);
    let exec_of = |messages: Vec<Any>| {
        TxMessage::of(&MsgExec {
            grantee: address_of(DEPLOY),
            msgs: messages,
        })
    };
    let encryption_key = any_of(&MsgSetEncryptionKey {
        signer: address_of("alice"),
        ..Default::default()
    });
    let cases = [
        (
            exec_of(vec![send_one("alice", "bob").as_any().clone()]),
            "carries other messages",
        ),
        (
            exec_of(vec![
                send_one("alice", "bob").as_any().clone(),
                any_of(&MsgExec {
                    grantee: address_of(DEPLOY),
                    msgs: vec![encryption_key],
                }),
            ]),
            "ID-67",
        ),
        (
            // ID-74: the ante decorator descends into MsgHostingExec for ID-67 too.
            TxMessage::of(&MsgHostingExec {
                signer: address_of("alice"),
                identity_id: 1,
                msgs: vec![any_of(&MsgSetEncryptionKey {
                    signer: address_of("alice"),
                    ..Default::default()
                })],
            }),
            "ID-67",
        ),
        (
            TxMessage::of(&MsgHostingExec {
                signer: address_of("alice"),
                identity_id: 1,
                msgs: vec![Any {
                    type_url: MsgExec::type_url(),
                    value: vec![0xff].into(),
                }],
            }),
            "cannot be read",
        ),
    ];

    for (message, said) in cases {
        let refused = sent(&call, &[DEPLOY], vec![send_one("alice", "bob"), message]).await;

        let Err(ChainError::Failed(failure)) = refused else {
            panic!("{said} gave {refused:?}");
        };
        assert_eq!(failure.code, "approval_out_of_scope", "{said}");
        assert!(failure.message.contains(said), "{}", failure.message);
    }
    let (broadcast, simulations) = tx_raws(&world);
    assert_eq!(
        (broadcast.len(), simulations),
        (1, 1),
        "only alice's grants were simulated and broadcast"
    );
}

/// The key a delegated key acts for is the active key its identity has on the chain now;
/// `approval_out_of_scope` without such an identity.
#[scenario]
async fn a_delegated_key_acts_for_the_active_key_of_its_identity_on_the_chain() {
    let (world, signer) = world();
    let call = call_with(&world, signer, &[]);
    let chain = call.ports.chain.reading();

    let found = chain.delegated(&label(DEPLOY), scope()).await.unwrap();
    let missing = chain
        .delegated(
            &label(DEPLOY),
            Delegation {
                identity: "nobody-here".to_owned(),
                ..scope()
            },
        )
        .await
        .unwrap_err();

    assert_eq!(found.acts_for, substitute_public_key("alice").address());
    assert_eq!(missing.code, "approval_out_of_scope");
    assert!(
        missing.message.contains("no identity nobody-here"),
        "{}",
        missing.message
    );
}

/// The scope of `deploy` when it may send a `MsgHostingExec`: `MsgSend` and `MsgHostingExec` of
/// `acme`, the inner types `MsgSend` and `MsgCloseDeployment` (ID-74, XV-58).
fn hosting_scope() -> Delegation {
    Delegation {
        messages: vec![MsgSend::type_url(), MsgHostingExec::type_url()],
        hosting_exec_messages: vec![MsgCloseDeployment::type_url(), MsgSend::type_url()],
        ..scope()
    }
}

/// `deploy` as a delegated key of the scope `delegation` acting for `alice`.
fn hosting_deploy(delegation: Delegation) -> NamedKey {
    NamedKey {
        label: label(DEPLOY),
        public_key: substitute_public_key(DEPLOY),
        delegated: Some(Delegated {
            delegation,
            acts_for: substitute_public_key("alice").address(),
        }),
    }
}

/// A `MsgHostingExec` of the hosting account of `acme` that executes `inner`.
fn hosting_exec_of(inner: Vec<Any>) -> TxMessage {
    TxMessage::of(&MsgHostingExec {
        signer: address_of("alice"),
        identity_id: 1,
        msgs: inner,
    })
}

/// The hosting account of `acme`, identity 1: the one signer of the messages a `MsgHostingExec`
/// executes (ID-74).
fn hosting_account() -> String {
    x_ports::chain::identity::hosting_account(1).to_string()
}

fn close_deployment() -> Any {
    any_of(&MsgCloseDeployment {
        id: Some(DeploymentId {
            owner: hosting_account(),
            dseq: 1,
        }),
    })
}

fn hosted_send() -> Any {
    any_of(&MsgSend {
        from_address: hosting_account(),
        to_address: address_of("bob"),
        amount: vec![coin(1)],
    })
}

/// A delegated key's `MsgHostingExec` carries only the inner types of its scope (X-29, XV-58):
/// any other is `approval_out_of_scope` before anything is simulated, even when the chain
/// holds a grant that would let it through.
#[scenario]
async fn a_delegated_key_s_hosting_exec_with_an_inner_type_off_its_list_is_refused_before_simulation()
 {
    let (world, _) = world();
    let narrow = Delegation {
        hosting_exec_messages: vec![MsgSend::type_url()],
        ..hosting_scope()
    };
    let signer =
        Rc::new(SubstituteSigner::with_keys(&["alice", "bob"]).delegating(DEPLOY, narrow.clone()));
    let call = call_naming(&world, signer, vec![hosting_deploy(narrow)]);

    for (case, inner) in [
        ("an inner type off the list", vec![close_deployment()]),
        (
            "one inner type off the list among listed ones",
            vec![hosted_send(), close_deployment()],
        ),
    ] {
        let refused = sent(&call, &[DEPLOY], vec![hosting_exec_of(inner)]).await;

        let Err(ChainError::Failed(failure)) = refused else {
            panic!("{case} gave {refused:?}");
        };
        assert_eq!(failure.code, "approval_out_of_scope", "{case}");
        assert!(
            failure.message.contains("MsgCloseDeployment")
                && failure.message.contains("inner types"),
            "{case}: {}",
            failure.message
        );
    }
    let (broadcast, simulations) = tx_raws(&world);
    assert_eq!((broadcast.len(), simulations), (0, 0), "nothing was sent");
}

/// The grant the chain port looks for on `MsgHostingExec` is a `HostingExecAuthorization` of
/// the key `alice` gives (ID-80): it recognizes it, and refuses before simulation, with
/// `approval_out_of_scope`, an inner type the grant's own list lacks, though the key's scope has
/// it; a grant `alice` has not made is refused as for any type.
#[scenario]
async fn a_hosting_exec_authorization_is_the_grant_of_a_hosting_exec_and_its_list_is_checked() {
    let (world, _) = world();
    let signer =
        Rc::new(SubstituteSigner::with_keys(&["alice", "bob"]).delegating(DEPLOY, hosting_scope()));
    let refused = |outcome: Result<x_ports::chain::Submitted, ChainError>, case: &str| {
        let Err(ChainError::Failed(failure)) = outcome else {
            panic!("{case} gave {outcome:?}");
        };
        assert_eq!(failure.code, "approval_out_of_scope", "{case}");
        failure.message
    };
    let deploy = call_naming(
        &world,
        signer.clone(),
        vec![hosting_deploy(hosting_scope())],
    );

    let message = refused(
        sent(
            &deploy,
            &[DEPLOY],
            vec![hosting_exec_of(vec![hosted_send()])],
        )
        .await,
        "no grant",
    );
    assert!(message.contains("granted it no"), "{message}");

    let alice = call_with(&world, signer.clone(), &["alice"]);
    sent(
        &alice,
        &["alice"],
        vec![
            TxMessage::of(&MsgGrant {
                granter: address_of("alice"),
                grantee: address_of(DEPLOY),
                grant: Some(Grant {
                    authorization: Some(any_of(&HostingExecAuthorization {
                        msg_type_urls: vec![MsgSend::type_url()],
                        budget_subject: None,
                    })),
                    expiration: None,
                }),
            }),
            allowance_for_exec(),
        ],
    )
    .await
    .unwrap();

    sent(
        &deploy,
        &[DEPLOY],
        vec![hosting_exec_of(vec![hosted_send()])],
    )
    .await
    .unwrap();
    let message = refused(
        sent(
            &deploy,
            &[DEPLOY],
            vec![hosting_exec_of(vec![hosted_send(), close_deployment()])],
        )
        .await,
        "an inner type the grant does not list",
    );
    assert!(
        message.contains("MsgCloseDeployment") && message.contains("HostingExecAuthorization"),
        "{message}"
    );
    let (broadcast, simulations) = tx_raws(&world);
    assert_eq!(
        (broadcast.len(), simulations),
        (2, 2),
        "alice's grants and the one hosting exec were sent, no more"
    );
}

/// Two `MsgHostingExec` in one `MsgExec`: each one's inner types are checked against the scope's
/// list, so one with a type off it refuses the transaction before anything is simulated, and two
/// of listed types pass the port's check.
#[scenario]
async fn every_hosting_exec_of_a_delegated_key_s_transaction_is_checked_against_its_list() {
    let (world, _) = world();
    let narrow = Delegation {
        hosting_exec_messages: vec![MsgSend::type_url()],
        ..hosting_scope()
    };
    let signer =
        Rc::new(SubstituteSigner::with_keys(&["alice", "bob"]).delegating(DEPLOY, narrow.clone()));
    let call = call_naming(&world, signer.clone(), vec![hosting_deploy(narrow)]);

    let refused = sent(
        &call,
        &[DEPLOY],
        vec![
            hosting_exec_of(vec![hosted_send()]),
            hosting_exec_of(vec![close_deployment()]),
        ],
    )
    .await;

    let Err(ChainError::Failed(failure)) = refused else {
        panic!("one off the list gave {refused:?}");
    };
    assert_eq!(failure.code, "approval_out_of_scope");
    assert!(
        failure.message.contains("MsgCloseDeployment"),
        "{}",
        failure.message
    );
    let (broadcast, simulations) = tx_raws(&world);
    assert_eq!((broadcast.len(), simulations), (0, 0), "nothing was sent");

    let alice = call_with(&world, signer, &["alice"]);
    sent(
        &alice,
        &["alice"],
        vec![
            TxMessage::of(&MsgGrant {
                granter: address_of("alice"),
                grantee: address_of(DEPLOY),
                grant: Some(Grant {
                    authorization: Some(any_of(&GenericAuthorization {
                        msg: MsgHostingExec::type_url(),
                    })),
                    expiration: None,
                }),
            }),
            allowance_for_exec(),
        ],
    )
    .await
    .unwrap();
    sent(
        &call,
        &[DEPLOY],
        vec![
            hosting_exec_of(vec![hosted_send()]),
            hosting_exec_of(vec![hosted_send()]),
        ],
    )
    .await
    .unwrap();
}

/// A `GenericAuthorization` on `MsgHostingExec` lets any inner type through on the chain (x never
/// grants one, but the chain port reads the grants as they are): the port's check of the grant
/// passes a type of the key's scope that the grant, being generic, does not list at all.
#[scenario]
async fn a_generic_authorization_on_hosting_exec_passes_the_port_s_check_of_the_grant() {
    let (world, _) = world();
    let signer =
        Rc::new(SubstituteSigner::with_keys(&["alice", "bob"]).delegating(DEPLOY, hosting_scope()));
    let alice = call_with(&world, signer.clone(), &["alice"]);
    sent(
        &alice,
        &["alice"],
        vec![
            TxMessage::of(&MsgGrant {
                granter: address_of("alice"),
                grantee: address_of(DEPLOY),
                grant: Some(Grant {
                    authorization: Some(any_of(&GenericAuthorization {
                        msg: MsgHostingExec::type_url(),
                    })),
                    expiration: None,
                }),
            }),
            allowance_for_exec(),
        ],
    )
    .await
    .unwrap();
    let deploy = call_naming(&world, signer, vec![hosting_deploy(hosting_scope())]);

    let sent_through = sent(
        &deploy,
        &[DEPLOY],
        vec![hosting_exec_of(vec![hosted_send()])],
    )
    .await;

    assert!(sent_through.is_ok(), "{sent_through:?}");
}
