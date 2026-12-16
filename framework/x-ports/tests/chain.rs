//! The chain port of a call on the substitute simple ports (x-spec, chapter "Łańcuch"): the
//! check of the node's chain id before any call, the node's status, typed queries and their
//! pages, accounts of every type, a strict reading of the node's answers, and a transaction from
//! its signature with the fee given to its block, signed by a bound key whose label the operation
//! passes, with the effects it reports on every outcome and, after its broadcast, an error whose
//! outcome is unknown. The port is bound to the call's network and to its context, which names
//! the keys it signs with and gets its cancellation and effects; once the call ended, the port
//! refuses everything with `call_ended`. Natively and as WASM:
//! `bin/test-scenarios.sh framework/x-ports chain`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use async_trait::async_trait;
use aura_chain_sdk::aura::identity::v1::{
    MsgCreateIdentity, MsgCreateIdentityResponse, QueryIdentityByNameRequest,
};
use aura_chain_sdk::aura::xs3::v1::{
    Bucket, BucketEntry, BucketFunds, EpochKey, LeaseId, Params, QueryBucketByAddressRequest,
    QueryBucketByAddressResponse, QueryBucketByLeaseRequest, QueryBucketByLeaseResponse,
    QueryBucketByRefRequest, QueryBucketByRefResponse, QueryBucketRequest, QueryBucketResponse,
    QueryBucketsByIdentityRequest, QueryBucketsByIdentityResponse,
    QueryBucketsByOrganizationRequest, QueryBucketsByOrganizationResponse, QueryBucketsRequest,
    QueryBucketsResponse, QueryEpochKeyResponse, QueryEpochKeysRequest, QueryEpochKeysResponse,
    QueryOrganizationFundsRequest, QueryOrganizationFundsResponse, QueryParamsResponse,
    QueryReplicasByProviderRequest, QueryReplicasByProviderResponse, QueryReplicasRequest,
    QueryReplicasResponse, QueryWrappedKeysRequest, QueryWrappedKeysResponse, Replica, WrappedKey,
    WrappedKeys,
};
use aura_chain_sdk::cosmos::bank::v1beta1::{
    MsgSend, QueryAllBalancesRequest, QueryAllBalancesResponse,
};
use aura_chain_sdk::cosmos::base::query::v1beta1::{PageRequest, PageResponse};
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use aura_chain_sdk::cosmos::tx::v1beta1::{AuthInfo, SimulateRequest, TxRaw};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use prost::Message as _;
use serde_json::{Value, json};
use x_core::network::LOCALNET;
use x_core::{CallContext, CallContextOptions, Cancellation, KeyLabel, NamedKey, Network};
use x_ports::chain::identity::{IDENTITY_BY_NAME, IDENTITY_NOT_FOUND};
use x_ports::chain::xs3::{self, BucketRecord};
use x_ports::chain::{AccountType, ChainError, Estimate, QueryMethod, RegisteredError, TxMessage};
use x_ports::network::{
    HttpAnswer, HttpCommand, HttpMethod, HttpRead, Network as NetworkPort, NetworkRead,
};
use x_ports::port_set::{CallBinding, CallLife, CallPorts, PortSet, SimplePorts};
use x_ports::signer::{Approval, Approved, KeyInfo, Signer, SignerRead};
use x_ports_substitute::chain_node::NodeAccount;
use x_ports_substitute::network::{
    ReceivedCall, ServerAnswer, SubstituteNetwork, SubstituteServer,
};
use x_ports_substitute::signer::substitute_public_key;
use x_ports_substitute::{ExampleWorld, SubstituteNode};
use x_scenario::scenario;

const ALL_BALANCES: QueryMethod<QueryAllBalancesRequest, QueryAllBalancesResponse> =
    QueryMethod::new("/cosmos.bank.v1beta1.Query/AllBalances");

/// The identity module's errors as a router lists them.
const IDENTITY_ERRORS: &[RegisteredError] = &[
    IDENTITY_NOT_FOUND,
    RegisteredError {
        codespace: "identity",
        code: 3,
        description: "invalid name",
    },
    RegisteredError {
        codespace: "identity",
        code: 4,
        description: "name taken",
    },
];

fn label(text: &str) -> KeyLabel {
    KeyLabel::parse(text).unwrap()
}

/// The test key `text` as a call names it.
fn named(text: &str) -> NamedKey {
    NamedKey {
        label: label(text),
        public_key: substitute_public_key(text),
        delegated: None,
    }
}

/// One call on the substitute ports: its ports, bound to its network and to its context, its
/// context, which names the keys the chain port signs with and gets the call's cancellation and
/// effects, and its life.
struct Call {
    ports: CallPorts,
    context: Rc<CallContext>,
    life: CallLife,
}

impl Call {
    /// Ends the call, as the flow does when it returns, and keeps its ports and context, as an
    /// operation that stashed them would.
    fn end(self) -> (CallPorts, Rc<CallContext>) {
        drop(self.life);

        (self.ports, self.context)
    }

    fn effect_kinds(&self) -> Vec<&'static str> {
        effect_kinds(&self.context)
    }
}

/// A call on `port_set` to `network` whose context names the test keys `labels` and carries
/// `cancellation`.
fn call_on(
    port_set: &PortSet,
    network: Option<Network>,
    labels: &[&str],
    cancellation: Cancellation,
) -> Call {
    let context = Rc::new(CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: labels.iter().map(|text| named(text)).collect(),
        cancellation,
    }));
    let (ports, life) = port_set.for_call(CallBinding {
        network,
        context: context.clone(),
    });

    Call {
        ports,
        context,
        life,
    }
}

/// A call on the localnet whose context names the test keys `labels`: the chain port signs with
/// the named key whose label the operation passes.
fn call_naming(world: &ExampleWorld, labels: &[&str]) -> Call {
    call_on(
        &PortSet::new(world.simple_ports()),
        Network::built_in(LOCALNET),
        labels,
        Cancellation::new(),
    )
}

/// A call on the localnet that names the test keys `alice`, `bob` and `carol`.
fn localnet_call(world: &ExampleWorld) -> Call {
    call_naming(world, &["alice", "bob", "carol"])
}

fn create(name: &str, key: &str) -> TxMessage {
    let address = substitute_public_key(key).address().to_string();

    TxMessage::of(&MsgCreateIdentity {
        control_key: address.clone(),
        name: name.to_owned(),
        active_key: address,
    })
}

/// A `MsgSend` of 1 uakt from the test key `from` to the test key `to`.
fn send_one(from: &str, to: &str) -> TxMessage {
    TxMessage::of(&MsgSend {
        from_address: substitute_public_key(from).address().to_string(),
        to_address: substitute_public_key(to).address().to_string(),
        amount: vec![ChainCoin {
            denom: "uakt".to_owned(),
            amount: "1".to_owned(),
        }],
    })
}

/// The fee a plan showed: 100000 gas assumed, times the localnet's adjustment 150000 gas for
/// 3750 uakt.
fn shown_fee(ports: &CallPorts) -> Estimate {
    let estimate = ports.chain.reading().estimate_of_gas(100_000).unwrap();
    assert_eq!(
        (estimate.gas_wanted(), estimate.fee().amount.as_str()),
        (150_000, "3750")
    );

    estimate
}

/// An estimate of a gas wanted is that gas as it is, with the fee of it at the localnet's price,
/// and an estimate cut at a limit keeps its gas below it and takes the limit above it.
#[scenario]
async fn an_estimate_of_a_gas_wanted_and_a_cut_estimate_take_no_adjustment() {
    let world = ExampleWorld::new();
    let call = localnet_call(&world);
    let reading = call.ports.chain.reading();

    let asked = reading.estimate_of_gas_wanted(100_000).unwrap();
    assert_eq!(
        (asked.gas_wanted(), asked.fee().amount.as_str()),
        (100_000, "2500")
    );
    let adjusted = reading.estimate_of_gas(100_000).unwrap();
    let cut = reading.estimate_at_most(adjusted.clone(), 120_000).unwrap();
    assert_eq!(
        (cut.gas_wanted(), cut.fee().amount.as_str()),
        (120_000, "3000")
    );
    let kept = reading.estimate_at_most(adjusted.clone(), 150_000).unwrap();
    assert_eq!(kept, adjusted);
}

fn localnet_rpc() -> String {
    Network::built_in(LOCALNET).unwrap().rpc
}

/// A server in front of the node: `answer` answers a call it wants to answer otherwise, given
/// the call's JSON-RPC method and params; the node answers the rest.
struct InFrontOfTheNode<Answer> {
    node: Rc<SubstituteNode>,
    answer: Answer,
}

impl<Answer> SubstituteServer for InFrontOfTheNode<Answer>
where
    Answer: Fn(&str, &Value) -> Option<ServerAnswer>,
{
    fn answer(&self, call: &ReceivedCall) -> ServerAnswer {
        let parsed: Value = serde_json::from_slice(&call.body).unwrap();
        let method = parsed["method"].as_str().unwrap();

        (self.answer)(method, &parsed["params"]).unwrap_or_else(|| self.node.answer(call))
    }
}

fn place_in_front(
    world: &ExampleWorld,
    answer: impl Fn(&str, &Value) -> Option<ServerAnswer> + 'static,
) {
    world.network.place(
        &localnet_rpc(),
        Rc::new(InFrontOfTheNode {
            node: world.node.clone(),
            answer,
        }),
    );
}

fn json_rpc_result(result: Value) -> ServerAnswer {
    ServerAnswer::Answer(HttpAnswer {
        status: 200,
        body: serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": 1, "result": result})).unwrap(),
    })
}

fn json_rpc_error(data: &str) -> ServerAnswer {
    let error = json!({"code": -32603, "message": "Internal error", "data": data});

    ServerAnswer::Answer(HttpAnswer {
        status: 200,
        body: serde_json::to_vec(&json!({"jsonrpc": "2.0", "id": 1, "error": error})).unwrap(),
    })
}

fn effect_kinds(context: &CallContext) -> Vec<&'static str> {
    context.effects().iter().map(|effect| effect.kind).collect()
}

#[scenario]
async fn the_status_names_the_chain_and_its_height() {
    let world = ExampleWorld::new();
    let call = localnet_call(&world);

    let status = call.ports.chain.reading().status().await.unwrap();

    assert_eq!(
        (status.chain_id.as_str(), status.height),
        ("aura-local-1", 1200)
    );
}

#[scenario]
async fn a_node_of_another_chain_is_refused_before_any_call() {
    let world = ExampleWorld::new();
    world.node.set_chain_id("aura-other-1");
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();
    let request = QueryIdentityByNameRequest {
        name: "acme".to_owned(),
    };

    let status = chain.status().await.unwrap_err();
    let query = chain.query(IDENTITY_BY_NAME, &request).await;

    assert_eq!(status.code, "chain_id_mismatch");
    let Err(ChainError::Failed(query)) = query else {
        panic!("a query of another chain gave {query:?}");
    };
    assert_eq!(query.code, "chain_id_mismatch");
    let methods: Vec<String> = world
        .network
        .calls()
        .iter()
        .map(|call| serde_json::from_slice::<Value>(&call.body).unwrap()["method"].to_string())
        .collect();
    assert_eq!(
        methods,
        ["\"status\""],
        "the node is asked once, and nothing else"
    );
}

#[scenario]
async fn the_chain_id_is_asked_once_per_port_set() {
    let world = ExampleWorld::new();
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();
    let request = QueryIdentityByNameRequest {
        name: "acme".to_owned(),
    };

    chain.query(IDENTITY_BY_NAME, &request).await.unwrap();
    chain.query(IDENTITY_BY_NAME, &request).await.unwrap();

    let statuses = world
        .network
        .calls()
        .iter()
        .filter(|call| serde_json::from_slice::<Value>(&call.body).unwrap()["method"] == "status")
        .count();
    assert_eq!(statuses, 1);
}

#[scenario]
async fn a_missing_object_is_a_refusal_a_router_can_read() {
    let world = ExampleWorld::new();
    let call = localnet_call(&world);
    let request = QueryIdentityByNameRequest {
        name: "nobody".to_owned(),
    };

    let found = call
        .ports
        .chain
        .reading()
        .query(IDENTITY_BY_NAME, &request)
        .await;

    let Err(ChainError::Refused(refusal)) = found else {
        panic!("a missing identity was {found:?}");
    };
    assert!(refusal.is_not_found(), "{refusal:?}");
    assert_eq!(
        refusal
            .registered_in(IDENTITY_ERRORS)
            .map(|error| error.code),
        Some(2),
        "{refusal:?}"
    );
}

#[scenario]
async fn a_list_is_read_to_its_last_page() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    let balances = (0..250)
        .map(|index| (format!("denom{index:03}"), 1))
        .collect();
    world
        .node
        .set_account(&bob, NodeAccount::base(8, 0, balances));
    let call = localnet_call(&world);

    let denoms = call
        .ports
        .chain
        .reading()
        .query_every_page(
            ALL_BALANCES,
            |pagination| QueryAllBalancesRequest {
                address: bob.to_string(),
                pagination: Some(pagination),
                ..Default::default()
            },
            |response| (response.balances, response.pagination),
        )
        .await
        .unwrap();

    assert_eq!(denoms.len(), 250);
    assert_eq!(denoms[249].denom, "denom249");
}

#[scenario]
async fn an_account_of_every_type_is_read() {
    let world = ExampleWorld::new();
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();
    let types = [
        AccountType::Base,
        AccountType::Module,
        AccountType::ContinuousVesting,
        AccountType::DelayedVesting,
        AccountType::PeriodicVesting,
        AccountType::PermanentLocked,
    ];

    for (index, account_type) in types.into_iter().enumerate() {
        let address = substitute_public_key(&format!("holder-{index}")).address();
        world.node.set_account(
            &address,
            NodeAccount {
                account_type,
                account_number: 40 + index as u64,
                sequence: 5,
                balances: Vec::new(),
            },
        );

        let account = chain.account(&address).await.unwrap().unwrap();

        assert_eq!(
            (
                account.account_type,
                account.account_number,
                account.sequence
            ),
            (account_type, 40 + index as u64, 5)
        );
    }
}

#[scenario]
async fn a_vesting_account_signs_with_the_number_and_sequence_of_its_base_account() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    world.node.set_account(
        &bob,
        NodeAccount {
            account_type: AccountType::ContinuousVesting,
            account_number: 8,
            sequence: 0,
            balances: vec![("uakt".to_owned(), 25_000_000)],
        },
    );
    let call = localnet_call(&world);

    let submitted = call
        .ports
        .chain
        .submit(
            &[label("bob")],
            vec![create("beta-team", "bob")],
            &shown_fee(&call.ports),
        )
        .await
        .unwrap();

    assert_eq!(submitted.height, 1201);
    assert_eq!(world.node.account(&bob).unwrap().sequence, 1);
}

/// The key that signs is the one whose label the operation passes, among the keys the call
/// names: a command may sign a second transaction with a key a field of its request names.
#[scenario]
async fn a_transaction_is_signed_by_the_named_key_the_operation_passes() {
    let world = ExampleWorld::new();
    let alice = substitute_public_key("alice").address();
    let bob = substitute_public_key("bob").address();
    let call = call_naming(&world, &["alice", "bob"]);

    call.ports
        .chain
        .submit(
            &[label("bob")],
            vec![create("beta-team", "bob")],
            &shown_fee(&call.ports),
        )
        .await
        .unwrap();

    assert_eq!(world.node.account(&bob).unwrap().sequence, 1);
    assert_eq!(world.node.account(&alice).unwrap().sequence, 3);
}

/// A key the signer holds but the call does not name is `key_not_named`: nothing is simulated,
/// signed or sent with it (decision X-11).
#[scenario]
async fn a_key_the_call_does_not_name_signs_nothing() {
    let world = ExampleWorld::new();
    let call = call_naming(&world, &["alice", "bob"]);

    let estimated = call
        .ports
        .chain
        .reading()
        .estimate(&[label("carol")], &[create("beta-team", "carol")])
        .await;
    let submitted = call
        .ports
        .chain
        .submit(
            &[label("carol")],
            vec![create("beta-team", "carol")],
            &shown_fee(&call.ports),
        )
        .await;

    for refused in [estimated.map(|_| ()), submitted.map(|_| ())] {
        let Err(ChainError::Failed(failure)) = refused else {
            panic!("a key nobody named gave {refused:?}");
        };
        assert_eq!(failure.code, "key_not_named");
    }
    assert!(world.network.calls().is_empty());
    assert!(call.context.effects().is_empty());
}

/// Where the chain port talks and for which chain it signs is its binding's network: two calls
/// of one context on two networks send each transaction to its own network's node, signed for
/// its chain, which the node's check of the signature proves. The context names no network at
/// all; it gets the effects of both.
#[scenario]
async fn the_bound_network_decides_the_node_and_the_chain() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    let other = Network {
        name: "othernet".to_owned(),
        chain_id: "aura-other-1".to_owned(),
        rpc: "http://localhost:36657".to_owned(),
        ..Network::built_in(LOCALNET).unwrap()
    };
    let other_node = Rc::new(SubstituteNode::new(&other.chain_id, 50));
    other_node.set_account(
        &bob,
        NodeAccount::base(3, 0, vec![("uakt".to_owned(), 25_000_000)]),
    );
    world.network.place(&other.rpc, other_node.clone());
    let port_set = PortSet::new(world.simple_ports());
    let context = Rc::new(CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: vec![named("bob")],
        cancellation: Cancellation::new(),
    }));

    for network in [Network::built_in(LOCALNET).unwrap(), other.clone()] {
        let (ports, _life) = port_set.for_call(CallBinding {
            network: Some(network),
            context: context.clone(),
        });
        ports
            .chain
            .submit(
                &[label("bob")],
                vec![send_one("bob", "alice")],
                &shown_fee(&ports),
            )
            .await
            .unwrap();
    }

    assert_eq!(world.node.account(&bob).unwrap().sequence, 1);
    assert_eq!(other_node.account(&bob).unwrap().sequence, 1);
    let networks: Vec<Value> = context
        .effects_as_json()
        .into_iter()
        .filter(|effect| effect["kind"] == "tx_broadcast")
        .map(|effect| effect["network"].clone())
        .collect();
    assert_eq!(networks, [json!("localnet"), json!("othernet")]);
}

/// A reading call of the network port, as an operation would send it.
fn get_status() -> HttpRead {
    HttpRead {
        method: HttpMethod::Get,
        address: format!("{}/status", localnet_rpc()),
        content_type: String::new(),
        headers: Vec::new(),
        body: Vec::new(),
        tls_roots: None,
    }
}

/// A changing call of the network port, as an operation would send it.
fn post_to_the_node() -> HttpCommand {
    HttpCommand {
        address: localnet_rpc(),
        content_type: "application/json".to_owned(),
        headers: Vec::new(),
        body: b"{}".to_vec(),
        tls_roots: None,
    }
}

/// Once its call has ended, every operation of a port of the call is `call_ended`, reads
/// included, before anything is read, simulated, signed or sent.
#[scenario]
async fn every_operation_of_an_ended_call_is_call_ended() {
    let world = ExampleWorld::new();
    let call = localnet_call(&world);
    let fee = shown_fee(&call.ports);
    // An estimate made while the call lasts, which `estimate_at_most` takes after it ended.
    let kept = call.ports.chain.reading().estimate_of_gas(100_000).unwrap();
    let (ports, context) = call.end();
    let chain = ports.chain.reading();
    let bob = substitute_public_key("bob").address();
    let request = QueryIdentityByNameRequest {
        name: "acme".to_owned(),
    };

    let codes = [
        chain.network().map(|_| ()).unwrap_err().code,
        chain.status().await.unwrap_err().code,
        x_core::Failure::from(chain.query(IDENTITY_BY_NAME, &request).await.unwrap_err()).code,
        x_core::Failure::from(
            chain
                .query_every_page(
                    ALL_BALANCES,
                    |pagination| QueryAllBalancesRequest {
                        address: bob.to_string(),
                        pagination: Some(pagination),
                        ..Default::default()
                    },
                    |response| (response.balances, response.pagination),
                )
                .await
                .unwrap_err(),
        )
        .code,
        chain.account(&bob).await.unwrap_err().code,
        x_core::Failure::from(
            chain
                .estimate(&[label("bob")], &[send_one("bob", "alice")])
                .await
                .unwrap_err(),
        )
        .code,
        chain.estimate_of_gas(100_000).unwrap_err().code,
        chain.estimate_of_gas_wanted(100_000).unwrap_err().code,
        // Under its limit the estimate is returned as it is, which an ended call must not allow.
        chain.estimate_at_most(kept, 200_000).unwrap_err().code,
        x_core::Failure::from(
            ports
                .chain
                .submit(&[label("bob")], vec![send_one("bob", "alice")], &fee)
                .await
                .unwrap_err(),
        )
        .code,
        ports
            .network
            .reading()
            .read(get_status())
            .await
            .unwrap_err()
            .code,
        ports
            .network
            .command(post_to_the_node())
            .await
            .unwrap_err()
            .code,
    ];

    assert!(codes.iter().all(|code| *code == "call_ended"), "{codes:?}");
    assert!(world.network.calls().is_empty());
    assert!(context.effects().is_empty());
    assert_eq!(world.node.account(&bob).unwrap().sequence, 0);
}

/// An operation that keeps the chain port of a call that named a key and uses it in a later call
/// that names none, a query on the same ports of the host, signs nothing: the earlier call has
/// ended, so its port is `call_ended`, and nothing reaches the node.
#[scenario]
async fn a_chain_port_kept_from_an_earlier_call_signs_nothing_in_a_later_one() {
    let world = ExampleWorld::new();
    let port_set = PortSet::new(world.simple_ports());
    let bob = substitute_public_key("bob").address();

    let earlier = call_on(
        &port_set,
        Network::built_in(LOCALNET),
        &["bob"],
        Cancellation::new(),
    );
    let fee = shown_fee(&earlier.ports);
    let kept = earlier.ports.chain.clone();
    drop(earlier);
    let calls_before = world.network.calls().len();

    let later = call_on(
        &port_set,
        Network::built_in(LOCALNET),
        &[],
        Cancellation::new(),
    );
    let estimated = kept
        .reading()
        .estimate(&[label("bob")], &[send_one("bob", "alice")])
        .await;
    let submitted = kept
        .submit(&[label("bob")], vec![send_one("bob", "alice")], &fee)
        .await;

    for refused in [estimated.map(|_| ()), submitted.map(|_| ())] {
        let Err(ChainError::Failed(failure)) = refused else {
            panic!("a kept chain port gave {refused:?}");
        };
        assert_eq!(failure.code, "call_ended");
    }
    assert_eq!(world.network.calls().len(), calls_before);
    assert!(later.context.effects().is_empty());
    assert_eq!(world.node.account(&bob).unwrap().sequence, 0);
}

/// A person at the signer who never answers, and Ctrl-C once the signer is asked; the question's
/// future marks when it is dropped.
struct NeverAnswersAndCancels {
    inner: Rc<dyn Signer>,
    cancellation: Cancellation,
    question_dropped: Rc<Cell<bool>>,
}

/// Marks its flag when dropped.
struct MarksWhenDropped(Rc<Cell<bool>>);

impl Drop for MarksWhenDropped {
    fn drop(&mut self) {
        self.0.set(true);
    }
}

#[async_trait(?Send)]
impl SignerRead for NeverAnswersAndCancels {
    async fn keys(&self) -> Result<Vec<KeyInfo>, x_core::Failure> {
        self.inner.keys().await
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, x_core::Failure> {
        self.inner.key(label).await
    }
}

#[async_trait(?Send)]
impl Signer for NeverAnswersAndCancels {
    async fn approve(&self, _approval: Approval) -> Result<Approved, x_core::Failure> {
        let _question = MarksWhenDropped(self.question_dropped.clone());
        self.cancellation.cancel();

        std::future::pending().await
    }

    async fn open_bucket_keys(
        &self,
        opening: &x_ports::signer::BucketOpening,
    ) -> Result<x_ports::signer::OpenedAnswer, x_core::Failure> {
        self.inner.open_bucket_keys(opening).await
    }
}

/// Ctrl-C while the signer is asked ends the call with `cancelled` at once, not when the person
/// answers: the signer's question is dropped, so no signature comes, and nothing is broadcast.
#[scenario]
async fn a_call_cancelled_while_the_signer_is_asked_ends_at_once_and_broadcasts_nothing() {
    let world = ExampleWorld::new();
    let cancellation = Cancellation::new();
    let question_dropped = Rc::new(Cell::new(false));
    let simple = SimplePorts {
        signer: Rc::new(NeverAnswersAndCancels {
            inner: world.signer.clone(),
            cancellation: cancellation.clone(),
            question_dropped: question_dropped.clone(),
        }),
        ..world.simple_ports()
    };
    let call = call_on(
        &PortSet::new(simple),
        Network::built_in(LOCALNET),
        &["bob"],
        cancellation,
    );

    let cancelled = call
        .ports
        .chain
        .submit(
            &[label("bob")],
            vec![send_one("bob", "alice")],
            &shown_fee(&call.ports),
        )
        .await;

    let Err(ChainError::Failed(failure)) = cancelled else {
        panic!("a call cancelled at the signer gave {cancelled:?}");
    };
    assert_eq!(failure.code, "cancelled");
    assert!(question_dropped.get(), "the signer's question was dropped");
    assert!(call.context.effects().is_empty());
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

/// The extra TLS roots of the call's network go with every call of the chain port, a reading
/// one and a changing one, and a network without them sends none (decision X-10).
#[scenario]
async fn the_tls_roots_of_the_network_go_with_every_call_to_its_node() {
    let world = ExampleWorld::new();
    let roots = "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    let mut rooted = Network::built_in(LOCALNET).unwrap();
    rooted.tls_roots = Some(roots.to_owned());
    let port_set = PortSet::new(world.simple_ports());
    let call = call_on(&port_set, Some(rooted), &["bob"], Cancellation::new());

    call.ports.chain.reading().status().await.unwrap();
    call.ports
        .chain
        .submit(
            &[label("bob")],
            vec![send_one("bob", "alice")],
            &shown_fee(&call.ports),
        )
        .await
        .unwrap();

    let received = world.network.calls();
    assert!(received.iter().any(|call| call.changing));
    assert!(received.iter().any(|call| !call.changing));
    for sent in &received {
        assert_eq!(sent.tls_roots.as_deref(), Some(roots), "{sent:?}");
    }

    let plain = call_on(
        &port_set,
        Network::built_in(LOCALNET),
        &[],
        Cancellation::new(),
    );
    plain.ports.chain.reading().status().await.unwrap();
    assert_eq!(world.network.calls().last().unwrap().tls_roots, None);
}

/// A network on which Ctrl-C lands while the changing call is on its way out, e.g. while the
/// connection is made: after the chain port's last check, before a byte of the request left.
struct CancelsWhenSending {
    inner: Rc<SubstituteNetwork>,
    cancellation: Cancellation,
}

#[async_trait(?Send)]
impl NetworkRead for CancelsWhenSending {
    async fn read(&self, request: HttpRead) -> Result<HttpAnswer, x_core::Failure> {
        self.inner.read(request).await
    }

    async fn pause(&self, duration: std::time::Duration) {
        self.inner.pause(duration).await;
    }
}

#[async_trait(?Send)]
impl NetworkPort for CancelsWhenSending {
    async fn command(
        &self,
        context: &CallContext,
        request: HttpCommand,
    ) -> Result<HttpAnswer, x_core::Failure> {
        self.cancellation.cancel();

        self.inner.command(context, request).await
    }
}

/// Ctrl-C after the signature and before the transaction leaves sends nothing: the network port
/// checks the call's cancellation right before the request leaves, so the call ends with
/// `cancelled`, no `command_sent` and no `tx_broadcast`, and the node never sees it.
#[scenario]
async fn a_call_cancelled_before_the_transaction_leaves_broadcasts_nothing() {
    let world = ExampleWorld::new();
    let cancellation = Cancellation::new();
    let simple = SimplePorts {
        network: Rc::new(CancelsWhenSending {
            inner: world.network.clone(),
            cancellation: cancellation.clone(),
        }),
        ..world.simple_ports()
    };
    let call = call_on(
        &PortSet::new(simple),
        Network::built_in(LOCALNET),
        &["bob"],
        cancellation,
    );

    let cancelled = call
        .ports
        .chain
        .submit(
            &[label("bob")],
            vec![send_one("bob", "alice")],
            &shown_fee(&call.ports),
        )
        .await;

    let Err(ChainError::Failed(failure)) = cancelled else {
        panic!("a call cancelled on its way out gave {cancelled:?}");
    };
    assert_eq!(failure.code, "cancelled");
    assert!(call.context.effects().is_empty());
    assert!(world.network.calls().iter().all(|call| !call.changing));
    let bob = substitute_public_key("bob").address();
    assert_eq!(world.node.account(&bob).unwrap().sequence, 0);
}

#[scenario]
async fn a_module_account_cannot_sign() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    world.node.set_account(
        &bob,
        NodeAccount {
            account_type: AccountType::Module,
            account_number: 8,
            sequence: 0,
            balances: Vec::new(),
        },
    );
    let call = localnet_call(&world);

    let refused = call
        .ports
        .chain
        .submit(
            &[label("bob")],
            vec![create("beta-team", "bob")],
            &shown_fee(&call.ports),
        )
        .await;

    let Err(ChainError::Failed(failure)) = refused else {
        panic!("a module account gave {refused:?}");
    };
    assert_eq!(failure.code, "account_cannot_sign");
    assert!(call.context.effects().is_empty());
}

#[scenario]
async fn an_answer_without_a_code_or_a_value_is_unreadable() {
    let wrong_answers = [
        json!({"response": {"log": "", "value": null, "codespace": ""}}),
        json!({"response": {"code": -1, "log": "", "value": null, "codespace": ""}}),
        json!({"response": {"code": "zero", "log": "", "value": null, "codespace": ""}}),
        json!({"response": {"code": 0, "log": "", "codespace": ""}}),
        json!({}),
    ];

    for wrong in wrong_answers {
        let world = ExampleWorld::new();
        let answer = wrong.clone();
        place_in_front(&world, move |method, _| {
            (method == "abci_query").then(|| json_rpc_result(answer.clone()))
        });
        let call = localnet_call(&world);
        let request = QueryIdentityByNameRequest {
            name: "acme".to_owned(),
        };

        let read = call
            .ports
            .chain
            .reading()
            .query(IDENTITY_BY_NAME, &request)
            .await;

        let Err(ChainError::Failed(failure)) = read else {
            panic!("the answer {wrong} gave {read:?}");
        };
        assert_eq!(failure.code, "node_answer_unreadable", "{wrong}");
    }
}

#[scenario]
async fn a_transaction_is_signed_with_the_fee_given_sent_and_taken_by_a_block() {
    let world = ExampleWorld::new();
    let signed_fees = Rc::new(RefCell::new(Vec::new()));
    let simulations = Rc::new(Cell::new(0));
    let (fees, simulated) = (signed_fees.clone(), simulations.clone());
    place_in_front(&world, move |method, params| {
        if params["path"] == "/cosmos.tx.v1beta1.Service/Simulate" {
            simulated.set(simulated.get() + 1);
        }
        if method == "broadcast_tx_sync" {
            let tx = BASE64.decode(params["tx"].as_str().unwrap()).unwrap();
            let raw = TxRaw::decode(tx.as_slice()).unwrap();
            let fee = AuthInfo::decode(raw.auth_info_bytes.as_ref())
                .unwrap()
                .fee
                .unwrap();
            fees.borrow_mut()
                .push((fee.amount[0].amount.clone(), fee.gas_limit));
        }
        None
    });
    let call = localnet_call(&world);

    let submitted = call
        .ports
        .chain
        .submit(
            &[label("bob")],
            vec![create("beta-team", "bob")],
            &shown_fee(&call.ports),
        )
        .await
        .unwrap();
    let response: MsgCreateIdentityResponse = submitted.response(0).unwrap();

    assert_eq!(*signed_fees.borrow(), [("3750".to_owned(), 150_000)]);
    assert_eq!(
        simulations.get(),
        0,
        "the fee given is signed, never simulated again"
    );
    assert_eq!(response.identity_id, 4);
    assert_eq!(submitted.height, 1201);
    assert_eq!(submitted.fee.amount.as_str(), "3750");
    let bob = substitute_public_key("bob").address();
    assert_eq!(world.node.account(&bob).unwrap().sequence, 1);
    assert_eq!(call.effect_kinds(), ["command_sent", "tx_broadcast"]);
}

/// A simulation pays a fee of 1 unit of the network's fee denomination, so the substitute node's
/// ante handler takes it and the simulation measures that gas: with a gas adjustment of 1 the
/// transaction asks for exactly the gas the substitute node's block uses, and the block takes it.
/// The substitute node's gas is its own measure, not the chain's (x-spec, "Plan i opłata").
#[scenario]
async fn a_simulation_pays_one_unit_of_fee_so_the_substitute_block_takes_its_gas_at_an_adjustment_of_1()
 {
    let world = ExampleWorld::new();
    let simulated_fees = Rc::new(RefCell::new(Vec::new()));
    let fees = simulated_fees.clone();
    place_in_front(&world, move |_, params| {
        if params["path"] == "/cosmos.tx.v1beta1.Service/Simulate" {
            let data = hex::decode(params["data"].as_str().unwrap()).unwrap();
            let request = SimulateRequest::decode(data.as_slice()).unwrap();
            let raw = TxRaw::decode(request.tx_bytes.as_ref()).unwrap();
            let fee = AuthInfo::decode(raw.auth_info_bytes.as_ref())
                .unwrap()
                .fee
                .unwrap();
            fees.borrow_mut().push(fee.amount);
        }
        None
    });
    let exact = Network {
        gas_adjustment: "1".to_owned(),
        ..Network::built_in(LOCALNET).unwrap()
    };
    let call = call_on(
        &PortSet::new(world.simple_ports()),
        Some(exact),
        &["bob"],
        Cancellation::new(),
    );
    let messages = vec![send_one("bob", "alice")];

    let estimate = call
        .ports
        .chain
        .reading()
        .estimate(&[label("bob")], &messages)
        .await
        .unwrap();
    let submitted = call
        .ports
        .chain
        .submit(&[label("bob")], messages, &estimate)
        .await
        .unwrap();

    let [simulated] = simulated_fees.borrow().clone().try_into().unwrap();
    assert_eq!(
        simulated
            .iter()
            .map(|coin| (coin.denom.as_str(), coin.amount.as_str()))
            .collect::<Vec<_>>(),
        [("uakt", "1")]
    );
    assert_eq!(estimate.gas_wanted(), estimate.gas_used());
    assert_eq!(
        (submitted.gas_wanted, submitted.gas_used),
        (estimate.gas_used(), estimate.gas_used())
    );
}

#[scenario]
async fn a_node_of_another_chain_is_refused_before_anything_is_signed() {
    let world = ExampleWorld::new();
    world.node.set_chain_id("aura-other-1");
    let call = localnet_call(&world);

    let refused = call
        .ports
        .chain
        .submit(
            &[label("alice")],
            vec![create("beta-team", "alice")],
            &shown_fee(&call.ports),
        )
        .await;

    let Err(ChainError::Failed(failure)) = refused else {
        panic!("another chain gave {refused:?}");
    };
    assert_eq!(failure.code, "chain_id_mismatch");
    assert!(call.context.effects().is_empty());
}

#[scenario]
async fn a_key_without_an_account_is_refused() {
    let world = ExampleWorld::new();
    let call = localnet_call(&world);

    let refused = call
        .ports
        .chain
        .submit(
            &[label("carol")],
            vec![create("carol-team", "carol")],
            &shown_fee(&call.ports),
        )
        .await;

    let Err(ChainError::Failed(failure)) = refused else {
        panic!("a key without an account gave {refused:?}");
    };
    assert_eq!(failure.code, "account_not_found");
}

/// A refusal of the messages in the block comes back with its codespace, and the block took the
/// fee: the node's `tx_result` holds the ante handler's `tx` event with `fee_payer`.
#[scenario]
async fn a_refusal_in_the_block_comes_back_with_its_codespace() {
    let world = ExampleWorld::new();
    let call = localnet_call(&world);

    let refused = call
        .ports
        .chain
        .submit(
            &[label("alice")],
            vec![create("acme", "alice")],
            &shown_fee(&call.ports),
        )
        .await;

    let Err(ChainError::RefusedInBlock {
        hash,
        refusal,
        fee_taken,
    }) = refused
    else {
        panic!("a taken name gave {refusal:?}", refusal = refused);
    };
    assert!(
        fee_taken,
        "the block took the fee of a refusal of its messages"
    );
    assert!(refusal.is("identity", 4), "{refusal:?}");
    assert_eq!(
        refusal.log,
        "failed to execute message; message index: 0: \"acme\": name taken"
    );
    assert_eq!(call.effect_kinds(), ["command_sent", "tx_broadcast"]);
    assert_eq!(call.context.effects_as_json()[1]["hash"], json!(hash));
}

/// A node that takes a transaction at `check_tx` and answers `tx_result` for it, as a chain
/// whose ante handler refused it in the block answers: no event, so no fee was taken. The node
/// behind it never sees the transaction.
fn place_a_block_that_refuses(world: &ExampleWorld, tx_result: Value) {
    place_in_front(world, move |method, params| match method {
        "broadcast_tx_sync" => {
            let tx = BASE64.decode(params["tx"].as_str().unwrap()).unwrap();
            let hash = hex::encode_upper(sha2_of(&tx));

            Some(json_rpc_result(
                json!({"code": 0, "data": "", "log": "", "codespace": "", "hash": hash}),
            ))
        }
        "tx" => Some(json_rpc_result(
            json!({"hash": "", "height": "1201", "index": 0, "tx_result": tx_result.clone()}),
        )),
        _ => None,
    });
}

/// A refusal of the ante handler in the block, e.g. a sequence another transaction of the block
/// used first, writes nothing: no fee and no sequence. The node's `tx_result` then holds no
/// event of the ante handler, and the error says the fee was not taken.
#[scenario]
async fn a_refusal_of_the_ante_handler_in_the_block_took_no_fee() {
    let world = ExampleWorld::new();
    place_a_block_that_refuses(
        &world,
        json!({
            "code": 32, "data": null, "codespace": "sdk", "info": "",
            "log": "account sequence mismatch, expected 1, got 0: incorrect account sequence",
            "gas_wanted": "150000", "gas_used": "0", "events": [],
        }),
    );
    let call = localnet_call(&world);

    let refused = call
        .ports
        .chain
        .submit(
            &[label("bob")],
            vec![send_one("bob", "alice")],
            &shown_fee(&call.ports),
        )
        .await;

    let Err(ChainError::RefusedInBlock {
        refusal, fee_taken, ..
    }) = refused.clone()
    else {
        panic!("a refusal of the ante handler gave {refused:?}");
    };
    assert!(!fee_taken, "the ante handler wrote nothing");
    assert!(refusal.is("sdk", 32), "{refusal:?}");
    let failure: x_core::Failure = refused.unwrap_err().into();
    assert!(
        failure
            .message
            .contains("whose ante handler refused it, so it changed nothing and paid no fee"),
        "{failure:?}"
    );
    assert_eq!(call.effect_kinds(), ["command_sent", "tx_broadcast"]);
}

/// A refusal in the block whose `tx_result` has no list of events says nothing of its fee: the
/// port does not guess, and the transaction's outcome is unknown.
#[scenario]
async fn a_refusal_in_the_block_without_its_events_is_unreadable() {
    let world = ExampleWorld::new();
    place_a_block_that_refuses(
        &world,
        json!({
            "code": 11, "data": null, "codespace": "sdk", "info": "",
            "log": "out of gas in location: WriteFlat; gasWanted: 150000, gasUsed: 150001",
            "gas_wanted": "150000", "gas_used": "150001",
        }),
    );
    let call = localnet_call(&world);

    let refused = call
        .ports
        .chain
        .submit(
            &[label("bob")],
            vec![send_one("bob", "alice")],
            &shown_fee(&call.ports),
        )
        .await;

    let Err(ChainError::OutcomeUnknown {
        failure, included, ..
    }) = refused
    else {
        panic!("a refusal without events gave {refused:?}");
    };
    assert_eq!(failure.code, "node_answer_unreadable");
    assert!(
        !included,
        "a block that refused took no transaction's effects"
    );
}

/// A block that took the transaction with code 0 and an answer that cannot be read is no
/// doubt about the transaction: it is on the chain, and the error says so.
#[scenario]
async fn a_transaction_in_a_block_with_code_zero_whose_data_cannot_be_read_is_included() {
    let world = ExampleWorld::new();
    world.node.set_inclusions_garbled(true);
    let call = localnet_call(&world);

    let refused = call
        .ports
        .chain
        .submit(
            &[label("bob")],
            vec![send_one("bob", "alice")],
            &shown_fee(&call.ports),
        )
        .await;

    let Err(ChainError::OutcomeUnknown {
        hash,
        failure,
        included,
    }) = refused
    else {
        panic!("an unreadable answer gave {refused:?}");
    };
    assert!(included, "the block took it with code 0");
    assert_eq!(failure.code, "node_answer_unreadable");
    assert_eq!(hash.len(), 64);
}

#[scenario]
async fn a_simulation_refuses_as_the_chain_does() {
    let world = ExampleWorld::new();
    let call = localnet_call(&world);

    let refused = call
        .ports
        .chain
        .reading()
        .estimate(&[label("alice")], &[create("acme", "alice")])
        .await;

    let Err(ChainError::Refused(refusal)) = refused else {
        panic!("a taken name gave {refused:?}");
    };
    assert!(refusal.is("sdk", 6), "{refusal:?}");
    assert!(
        refusal.log.starts_with(
            "rpc error: code = Unknown desc = failed to execute message; message index: 0: \
             \"acme\": name taken ["
        ),
        "{refusal:?}"
    );
    assert_eq!(
        refusal
            .registered_in(IDENTITY_ERRORS)
            .map(|error| error.code),
        Some(4)
    );
}

#[scenario]
async fn a_readable_refusal_of_check_tx_reports_no_broadcast() {
    let world = ExampleWorld::new();
    let refusal = json!({"code": 32, "data": "", "log": "account sequence mismatch, expected 1, got 0: incorrect account sequence", "codespace": "sdk", "hash": ""});
    place_in_front(&world, move |method, _| {
        (method == "broadcast_tx_sync").then(|| json_rpc_result(refusal.clone()))
    });
    let call = localnet_call(&world);

    let refused = call
        .ports
        .chain
        .submit(
            &[label("bob")],
            vec![create("beta-team", "bob")],
            &shown_fee(&call.ports),
        )
        .await;

    let Err(ChainError::Refused(refusal)) = refused else {
        panic!("a refusing check gave {refused:?}");
    };
    assert!(refusal.is("sdk", 32), "{refusal:?}");
    assert_eq!(call.effect_kinds(), ["command_sent"]);
}

/// The ante handler takes the fee before the messages: a payer whose balance is smaller than
/// the fee is refused at `check_tx` with the SDK's `insufficient funds`, and nothing reaches a
/// block.
#[scenario]
async fn a_fee_the_signer_cannot_pay_is_refused_at_check_tx() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    world.node.set_account(
        &bob,
        NodeAccount::base(8, 0, vec![("uakt".to_owned(), 3_749)]),
    );
    let call = localnet_call(&world);

    let refused = call
        .ports
        .chain
        .submit(
            &[label("bob")],
            vec![create("beta-team", "bob")],
            &shown_fee(&call.ports),
        )
        .await;

    let Err(ChainError::Refused(refusal)) = refused else {
        panic!("a fee nobody can pay gave {refused:?}");
    };
    assert!(refusal.is("sdk", 5), "{refusal:?}");
    assert!(
        refusal
            .log
            .contains("spendable balance 3749uakt is smaller than 3750uakt"),
        "{refusal:?}"
    );
    assert_eq!(call.effect_kinds(), ["command_sent"]);
    assert!(world.node.delivered_fees().is_empty());
    assert_eq!(world.node.account(&bob).unwrap().sequence, 0);
}

/// The fee leaves the payer's balance in the block, before the messages, which take what they
/// cost: the name's price and the deposit of an identity.
#[scenario]
async fn a_block_takes_the_fee_and_what_the_messages_cost() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    let call = localnet_call(&world);

    call.ports
        .chain
        .submit(
            &[label("bob")],
            vec![create("beta-team", "bob")],
            &shown_fee(&call.ports),
        )
        .await
        .unwrap();

    // 25000000 less the fee of 3750, the price of a name of nine letters, 5000000, and the
    // deposit of 5000000.
    assert_eq!(
        world.node.account(&bob).unwrap().balances,
        vec![("uakt".to_owned(), 14_996_250)]
    );
}

/// How a node answers a broadcast in a test.
type BroadcastAnswer = fn() -> ServerAnswer;

#[scenario]
async fn every_other_outcome_of_the_broadcast_reports_its_hash() {
    let outcomes: [(&str, BroadcastAnswer, &str); 4] = [
        ("a timeout", || ServerAnswer::Silent, "request_timed_out"),
        (
            "a JSON-RPC error",
            || json_rpc_error("tx already exists in cache"),
            "node_call_failed",
        ),
        (
            "an answer without a code",
            || json_rpc_result(json!({"log": "", "codespace": "", "hash": ""})),
            "node_answer_unreadable",
        ),
        (
            "an answer that is no JSON",
            || {
                ServerAnswer::Answer(HttpAnswer {
                    status: 502,
                    body: b"bad gateway".to_vec(),
                })
            },
            "node_call_failed",
        ),
    ];

    for (outcome, answer, code) in outcomes {
        let world = ExampleWorld::new();
        let sent = Rc::new(RefCell::new(None));
        let keeps = sent.clone();
        place_in_front(&world, move |method, params| {
            if method != "broadcast_tx_sync" {
                return None;
            }
            let tx = BASE64.decode(params["tx"].as_str().unwrap()).unwrap();
            *keeps.borrow_mut() = Some(hex::encode_upper(sha2_of(&tx)));
            Some(answer())
        });
        let call = localnet_call(&world);

        let refused = call
            .ports
            .chain
            .submit(
                &[label("bob")],
                vec![create("beta-team", "bob")],
                &shown_fee(&call.ports),
            )
            .await;

        // No block was seen: the outcome is unknown, and nothing proves the transaction is in one.
        let error = refused.unwrap_err();
        assert!(
            matches!(
                error,
                x_ports::chain::ChainError::OutcomeUnknown {
                    included: false,
                    ..
                }
            ),
            "{outcome}: {error:?}"
        );
        let failure: x_core::Failure = error.into();
        assert_eq!(failure.code, code, "{outcome}");
        let broadcast = call.context.effects_as_json().pop().unwrap();
        assert_eq!(broadcast["kind"], json!("tx_broadcast"), "{outcome}");
        assert_eq!(
            broadcast["hash"],
            json!(sent.borrow().clone().unwrap()),
            "{outcome}"
        );
    }
}

fn sha2_of(bytes: &[u8]) -> Vec<u8> {
    use sha2::Digest as _;

    sha2::Sha256::digest(bytes).to_vec()
}

#[scenario]
async fn a_look_for_the_block_that_failed_is_tried_again() {
    let world = ExampleWorld::new();
    let looks = Rc::new(Cell::new(0));
    let counted = looks.clone();
    place_in_front(&world, move |method, _| {
        if method != "tx" {
            return None;
        }
        counted.set(counted.get() + 1);
        (counted.get() <= 2).then_some(ServerAnswer::Silent)
    });
    let call = localnet_call(&world);

    let submitted = call
        .ports
        .chain
        .submit(
            &[label("bob")],
            vec![create("beta-team", "bob")],
            &shown_fee(&call.ports),
        )
        .await
        .unwrap();

    assert_eq!(submitted.height, 1201);
    assert_eq!(looks.get(), 3);
}

/// Sends a transaction whose looks are answered by `answer` (given the look's number from 1; `None`
/// lets the node answer); the number of looks, and what the submit gave.
async fn submit_with_looks_answered(
    answer: fn(u32) -> Option<ServerAnswer>,
) -> (u32, Result<x_ports::chain::Submitted, ChainError>) {
    let world = ExampleWorld::new();
    let looks = Rc::new(Cell::new(0_u32));
    let counted = looks.clone();
    place_in_front(&world, move |method, _| {
        if method != "tx" {
            return None;
        }
        counted.set(counted.get() + 1);
        answer(counted.get())
    });
    let call = localnet_call(&world);

    let submitted = call
        .ports
        .chain
        .submit(
            &[label("bob")],
            vec![create("beta-team", "bob")],
            &shown_fee(&call.ports),
        )
        .await;

    (looks.get(), submitted)
}

fn answered(status: u16, body: &[u8]) -> Option<ServerAnswer> {
    Some(ServerAnswer::Answer(HttpAnswer {
        status,
        body: body.to_vec(),
    }))
}

#[scenario]
async fn a_look_answered_with_neither_a_result_nor_an_error_is_waited_out() {
    let (looks, submitted) = submit_with_looks_answered(|look| {
        if look <= 2 {
            answered(200, br#"{"jsonrpc":"2.0","id":1}"#)
        } else {
            None
        }
    })
    .await;

    let submitted = submitted.expect("the third look finds the transaction");
    assert_eq!(submitted.height, 1201);
    assert_eq!(looks, 3);
}

#[scenario]
async fn a_json_rpc_error_other_than_not_found_ends_the_wait_at_once() {
    let (looks, submitted) =
        submit_with_looks_answered(|_| Some(json_rpc_error("transaction indexing is disabled")))
            .await;

    let Err(ChainError::OutcomeUnknown {
        failure, included, ..
    }) = submitted
    else {
        panic!("a JSON-RPC error at the look gave {submitted:?}");
    };
    assert_eq!(looks, 1, "the wait did not go on");
    assert_eq!(failure.code, "node_call_failed");
    assert!(!included);
}

#[scenario]
async fn a_failure_that_is_not_transient_ends_the_wait_at_once() {
    // The network port refuses a redirect, which x never follows: no look after it can differ.
    let (looks, submitted) = submit_with_looks_answered(|_| answered(302, b"")).await;

    let Err(ChainError::OutcomeUnknown {
        failure, included, ..
    }) = submitted
    else {
        panic!("a redirect at the look gave {submitted:?}");
    };
    assert_eq!(looks, 1, "the wait did not go on");
    assert_eq!(failure.code, "redirect_not_followed");
    assert!(!included);
}

#[scenario]
async fn a_transaction_no_block_takes_ends_with_tx_not_included_and_its_effect() {
    let world = ExampleWorld::new();
    world.node.set_looks_before_inclusion(u32::MAX);
    let call = localnet_call(&world);

    let refused = call
        .ports
        .chain
        .submit(
            &[label("bob")],
            vec![create("beta-team", "bob")],
            &shown_fee(&call.ports),
        )
        .await;

    // Broadcast and not seen in a block: its outcome is unknown, and the error names its hash.
    let Err(ChainError::OutcomeUnknown {
        hash,
        failure,
        included,
    }) = refused
    else {
        panic!("a transaction no block takes gave {refused:?}");
    };
    assert_eq!(failure.code, "tx_not_included");
    assert!(!included, "nothing proves a block took it");
    let broadcast = call.context.effects_as_json().pop().unwrap();
    assert_eq!(broadcast["kind"], json!("tx_broadcast"));
    assert_eq!(broadcast["network"], json!("localnet"));
    assert_eq!(broadcast["hash"], json!(hash));
}

#[scenario]
async fn a_node_that_stops_answering_after_the_broadcast_ends_with_tx_not_included() {
    let world = ExampleWorld::new();
    place_in_front(&world, |method, _| {
        (method == "tx").then_some(ServerAnswer::Silent)
    });
    let call = localnet_call(&world);

    let refused = call
        .ports
        .chain
        .submit(
            &[label("bob")],
            vec![create("beta-team", "bob")],
            &shown_fee(&call.ports),
        )
        .await;

    let failure: x_core::Failure = refused.unwrap_err().into();
    assert_eq!(failure.code, "tx_not_included");
    assert!(
        failure.message.contains("did not answer in time"),
        "{failure:?}"
    );
    assert_eq!(call.effect_kinds(), ["command_sent", "tx_broadcast"]);
}

const A_REF: &str = "bq7f3kaq2m4xr2t5wcy3z7aho";

/// The node answers every `abci_query` of `path` with `answer`, the `response` of CometBFT;
/// the request's protobuf, which the node got, goes to `seen`.
fn answer_query(
    world: &ExampleWorld,
    path: &'static str,
    seen: Rc<RefCell<Vec<Vec<u8>>>>,
    answer: impl Fn(&[u8]) -> Value + 'static,
) {
    place_in_front(world, move |method, params| {
        if method != "abci_query" || params["path"] != path {
            return None;
        }
        let data = hex::decode(params["data"].as_str().unwrap()).unwrap();
        let response = answer(&data);
        seen.borrow_mut().push(data);

        Some(json_rpc_result(json!({ "response": response })))
    });
}

fn query_value(message: &impl prost::Message) -> Value {
    json!({
        "code": 0, "log": "", "codespace": "",
        "value": BASE64.encode(message.encode_to_vec()),
    })
}

/// What a query for a missing object answers with: the SDK's code 22 and the module's error in
/// the log (`xs3/keeper/query_server.go`).
fn query_refusal(log: &str) -> Value {
    json!({"code": 22, "log": log, "codespace": "sdk", "value": null})
}

/// A refusal of a query with a module's own error, which the chain's gRPC status of
/// `FailedPrecondition` (`ErrCustodyMismatch`, `ErrBucketDestroyed`, ...) reaches the client as:
/// the SDK's "invalid request", code 18, with the module's text in the log.
fn query_precondition_refusal(log: &str) -> Value {
    json!({"code": 18, "log": log, "codespace": "sdk", "value": null})
}

fn a_bucket(id: u64) -> Bucket {
    Bucket {
        id,
        r#ref: A_REF.to_owned(),
        identity_id: 4,
        name: "docs".to_owned(),
        epoch: 1,
        ..Default::default()
    }
}

#[scenario]
async fn the_bucket_of_an_unknown_ref_is_bucket_not_found() {
    let world = ExampleWorld::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    answer_query(&world, xs3::BUCKET_BY_REF.path(), seen.clone(), |_| {
        query_refusal(&format!("ref {A_REF}: bucket not found: key not found"))
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let failure = xs3::bucket_of_ref(&chain, A_REF).await.unwrap_err();

    assert_eq!(failure.code, "bucket_not_found");
    assert_eq!(failure.kind, x_core::ErrorKind::NotFound);
    assert!(failure.message.contains(A_REF), "{failure:?}");
    assert_eq!(
        QueryBucketByRefRequest::decode(seen.borrow()[0].as_slice())
            .unwrap()
            .r#ref,
        A_REF
    );
    // As a read that may find nothing, the same refusal is no bucket.
    assert_eq!(xs3::bucket_by_ref(&chain, A_REF).await.unwrap(), None);
}

#[scenario]
async fn a_bucket_comes_with_its_stale_flag() {
    let world = ExampleWorld::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    answer_query(&world, xs3::BUCKET_BY_REF.path(), seen.clone(), |_| {
        query_value(&QueryBucketByRefResponse {
            bucket: Some(a_bucket(9)),
            stale: true,
        })
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let record = xs3::bucket_of_ref(&chain, A_REF).await.unwrap();

    assert_eq!(
        record,
        BucketRecord {
            bucket: a_bucket(9),
            stale: true
        }
    );
}

#[scenario]
async fn a_bucket_is_read_by_its_address_with_the_address_the_caller_wrote() {
    let world = ExampleWorld::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    answer_query(&world, xs3::BUCKET_BY_ADDRESS.path(), seen.clone(), |_| {
        query_value(&QueryBucketByAddressResponse {
            bucket: Some(a_bucket(3)),
            stale: false,
        })
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let record = xs3::bucket_by_address(&chain, "docs.acme").await.unwrap();

    assert_eq!(record.map(|record| record.bucket.id), Some(3));
    assert_eq!(
        QueryBucketByAddressRequest::decode(seen.borrow()[0].as_slice())
            .unwrap()
            .address,
        "docs.acme"
    );
}

#[scenario]
async fn an_answer_without_a_bucket_is_unreadable() {
    let world = ExampleWorld::new();
    answer_query(&world, xs3::BUCKET_BY_LEASE.path(), Rc::default(), |_| {
        query_value(&QueryBucketByLeaseResponse::default())
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let found = xs3::bucket_by_lease(&chain, LeaseId::default()).await;

    let Err(ChainError::Failed(failure)) = found else {
        panic!("{found:?}");
    };
    assert_eq!(failure.code, "node_answer_unreadable");
}

#[scenario]
async fn a_lease_without_a_replica_has_no_bucket() {
    let world = ExampleWorld::new();
    answer_query(&world, xs3::BUCKET_BY_LEASE.path(), Rc::default(), |_| {
        query_refusal("lease a/1/1/1/b/0: replica not found: key not found")
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let found = xs3::bucket_by_lease(&chain, LeaseId::default()).await;

    assert_eq!(found.unwrap(), None);
}

#[scenario]
async fn a_refusal_that_is_no_absence_stays_a_refusal() {
    let world = ExampleWorld::new();
    answer_query(&world, xs3::BUCKET_BY_REF.path(), Rc::default(), |_| {
        json!({
            "code": 18, "codespace": "sdk", "value": null,
            "log": "ref \"x\" has the character \"x\" outside a-z and 2-7: invalid bucket: invalid request",
        })
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let found = xs3::bucket_by_ref(&chain, A_REF).await;

    let Err(ChainError::Refused(refusal)) = found else {
        panic!("{found:?}");
    };
    assert_eq!(
        refusal.registered_in(xs3::ERRORS),
        Some(&xs3::INVALID_BUCKET)
    );
    // `bucket_of_ref` is the Failure of it: not `bucket_not_found`.
    let failure = xs3::bucket_of_ref(&chain, A_REF).await.unwrap_err();
    assert_eq!(failure.code, "chain_refused");
}

#[scenario]
async fn an_epoch_without_a_record_is_no_key_and_a_custody_platform_bucket_is_a_refusal() {
    let world = ExampleWorld::new();
    answer_query(&world, xs3::EPOCH_KEY.path(), Rc::default(), |data| {
        let request = aura_chain_sdk::aura::xs3::v1::QueryEpochKeyRequest::decode(data).unwrap();
        match request.epoch {
            1 => query_value(&QueryEpochKeyResponse {
                epoch_key: Some(EpochKey {
                    epoch: 1,
                    ..Default::default()
                }),
            }),
            2 => query_refusal("epoch 2 of bucket 5: epoch key not found: key not found"),
            _ => query_precondition_refusal(
                "bucket 5 has custody CUSTODY_PLATFORM: custody mismatch: invalid request",
            ),
        }
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let first = xs3::epoch_key(&chain, 5, 1).await.unwrap();
    let missing = xs3::epoch_key(&chain, 5, 2).await.unwrap();
    let mismatch = xs3::epoch_key(&chain, 5, 3).await;

    assert_eq!(first.map(|key| key.epoch), Some(1));
    assert_eq!(missing, None);
    let Err(ChainError::Refused(refusal)) = mismatch else {
        panic!("{mismatch:?}");
    };
    assert_eq!(
        refusal.registered_in(xs3::ERRORS),
        Some(&xs3::CUSTODY_MISMATCH)
    );
}

#[scenario]
async fn the_epoch_keys_are_read_to_their_last_page() {
    let world = ExampleWorld::new();
    answer_query(&world, xs3::EPOCH_KEYS.path(), Rc::default(), |data| {
        let request = QueryEpochKeysRequest::decode(data).unwrap();
        let first = request.pagination.unwrap().key.is_empty();
        query_value(&QueryEpochKeysResponse {
            epoch_keys: vec![EpochKey {
                epoch: if first { 1 } else { 2 },
                ..Default::default()
            }],
            pagination: Some(PageResponse {
                next_key: if first {
                    b"more".to_vec().into()
                } else {
                    Default::default()
                },
                total: 0,
            }),
        })
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let keys = xs3::epoch_keys(&chain, 5).await.unwrap();

    assert_eq!(keys.iter().map(|key| key.epoch).collect::<Vec<_>>(), [1, 2]);
}

/// The bytes of a response as the node answers them.
fn raw_value(bytes: &[u8]) -> Value {
    json!({"code": 0, "log": "", "codespace": "", "value": BASE64.encode(bytes)})
}

/// The page a request asks for: its key, empty for the first.
fn page_key(page: Option<PageRequest>) -> Vec<u8> {
    page.unwrap().key.to_vec()
}

/// The page of a list: followed by `next` unless that is empty.
fn page_after(next: &[u8]) -> Option<PageResponse> {
    Some(PageResponse {
        next_key: next.to_vec().into(),
        total: 0,
    })
}

fn entry(id: u64, stale: bool) -> BucketEntry {
    BucketEntry {
        bucket: Some(a_bucket(id)),
        stale,
    }
}

#[scenario]
async fn a_bucket_is_read_by_its_identifier_and_only_a_missing_one_is_none() {
    let world = ExampleWorld::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    answer_query(
        &world,
        xs3::BUCKET.path(),
        seen.clone(),
        |data| match QueryBucketRequest::decode(data).unwrap().bucket_id {
            1 => query_value(&QueryBucketResponse {
                bucket: Some(a_bucket(1)),
                stale: true,
            }),
            2 => query_value(&QueryBucketResponse {
                bucket: Some(a_bucket(2)),
                stale: false,
            }),
            3 => query_precondition_refusal("bucket 3: bucket destroyed: invalid request"),
            4 => query_precondition_refusal("bucket 4: bucket stale: invalid request"),
            _ => query_refusal("bucket 9: bucket not found: key not found"),
        },
    );
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let stale = xs3::bucket(&chain, 1).await.unwrap().unwrap();
    let fresh = xs3::bucket(&chain, 2).await.unwrap().unwrap();
    let destroyed = xs3::bucket(&chain, 3).await;
    let stale_error = xs3::bucket(&chain, 4).await;
    let missing = xs3::bucket(&chain, 9).await.unwrap();

    assert_eq!((stale.bucket.id, stale.stale), (1, true));
    assert_eq!((fresh.bucket.id, fresh.stale), (2, false));
    assert_eq!(missing, None);
    for (found, error) in [
        (destroyed, xs3::BUCKET_DESTROYED),
        (stale_error, xs3::BUCKET_STALE),
    ] {
        let Err(ChainError::Refused(refusal)) = found else {
            panic!("{found:?}");
        };
        assert_eq!(refusal.registered_in(xs3::ERRORS), Some(&error));
    }
    let asked: Vec<u64> = seen
        .borrow()
        .iter()
        .map(|data| {
            QueryBucketRequest::decode(data.as_slice())
                .unwrap()
                .bucket_id
        })
        .collect();
    assert_eq!(asked, [1, 2, 3, 4, 9]);
}

#[scenario]
async fn the_address_of_no_bucket_is_none_and_one_of_another_error_is_a_refusal() {
    let world = ExampleWorld::new();
    answer_query(
        &world,
        xs3::BUCKET_BY_ADDRESS.path(),
        Rc::default(),
        |data| match QueryBucketByAddressRequest::decode(data)
            .unwrap()
            .address
            .as_str()
        {
            "docs.acme" => query_refusal("address docs.acme: bucket not found: key not found"),
            _ => query_refusal("\"x\" is not a bucket address: invalid bucket: invalid request"),
        },
    );
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let none = xs3::bucket_by_address(&chain, "docs.acme").await;
    let other = xs3::bucket_by_address(&chain, "logs.acme").await;

    assert_eq!(none.unwrap(), None);
    let Err(ChainError::Refused(refusal)) = other else {
        panic!("{other:?}");
    };
    assert_eq!(
        refusal.registered_in(xs3::ERRORS),
        Some(&xs3::INVALID_BUCKET)
    );
}

#[scenario]
async fn the_bucket_of_a_lease_is_asked_with_the_lease() {
    let world = ExampleWorld::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    answer_query(&world, xs3::BUCKET_BY_LEASE.path(), seen.clone(), |_| {
        query_value(&aura_chain_sdk::aura::xs3::v1::QueryBucketByLeaseResponse {
            bucket: Some(a_bucket(2)),
            stale: true,
        })
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();
    let lease = LeaseId {
        owner: "aura1owner".to_owned(),
        dseq: 11,
        gseq: 2,
        oseq: 3,
        provider: "aura1provider".to_owned(),
        bseq: 4,
    };

    let record = xs3::bucket_by_lease(&chain, lease.clone())
        .await
        .unwrap()
        .unwrap();

    assert_eq!((record.bucket.id, record.stale), (2, true));
    assert_eq!(
        QueryBucketByLeaseRequest::decode(seen.borrow()[0].as_slice())
            .unwrap()
            .lease,
        Some(lease)
    );
}

#[scenario]
async fn a_bucket_the_chain_has_no_replica_state_of_for_a_bucket_is_a_refusal_not_none() {
    let world = ExampleWorld::new();
    answer_query(&world, xs3::BUCKET_BY_LEASE.path(), Rc::default(), |_| {
        query_refusal("bucket 4: bucket not found: key not found")
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let found = xs3::bucket_by_lease(&chain, LeaseId::default()).await;

    assert!(matches!(found, Err(ChainError::Refused(_))), "{found:?}");
}

#[scenario]
async fn every_bucket_is_read_to_the_last_page_and_stale_ones_stay() {
    let world = ExampleWorld::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    answer_query(&world, xs3::BUCKETS.path(), seen.clone(), |data| {
        let first = page_key(QueryBucketsRequest::decode(data).unwrap().pagination).is_empty();
        query_value(&QueryBucketsResponse {
            entries: vec![if first {
                entry(1, true)
            } else {
                entry(2, false)
            }],
            pagination: page_after(if first { b"next" } else { b"" }),
        })
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let records = xs3::buckets(&chain).await.unwrap();

    let read: Vec<(u64, bool)> = records
        .iter()
        .map(|record| (record.bucket.id, record.stale))
        .collect();
    assert_eq!(read, [(1, true), (2, false)]);
    assert_eq!(seen.borrow().len(), 2);
}

#[scenario]
async fn the_buckets_of_an_identity_are_read_with_its_id_on_every_page() {
    let world = ExampleWorld::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    answer_query(
        &world,
        xs3::BUCKETS_BY_IDENTITY.path(),
        seen.clone(),
        |data| {
            let request = QueryBucketsByIdentityRequest::decode(data).unwrap();
            let first = page_key(request.pagination).is_empty();
            query_value(&QueryBucketsByIdentityResponse {
                entries: vec![if first {
                    entry(1, false)
                } else {
                    entry(2, true)
                }],
                pagination: page_after(if first { b"next" } else { b"" }),
            })
        },
    );
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let records = xs3::buckets_by_identity(&chain, 7).await.unwrap();

    let read: Vec<(u64, bool)> = records
        .iter()
        .map(|record| (record.bucket.id, record.stale))
        .collect();
    assert_eq!(read, [(1, false), (2, true)]);
    let asked: Vec<u64> = seen
        .borrow()
        .iter()
        .map(|data| {
            QueryBucketsByIdentityRequest::decode(data.as_slice())
                .unwrap()
                .identity_id
        })
        .collect();
    assert_eq!(asked, [7, 7]);
}

#[scenario]
async fn the_buckets_of_an_organization_are_read_with_its_id_on_every_page() {
    let world = ExampleWorld::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    answer_query(
        &world,
        xs3::BUCKETS_BY_ORGANIZATION.path(),
        seen.clone(),
        |data| {
            let request = QueryBucketsByOrganizationRequest::decode(data).unwrap();
            let first = page_key(request.pagination).is_empty();
            query_value(&QueryBucketsByOrganizationResponse {
                entries: vec![if first {
                    entry(1, false)
                } else {
                    entry(2, false)
                }],
                pagination: page_after(if first { b"next" } else { b"" }),
            })
        },
    );
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let records = xs3::buckets_by_organization(&chain, 8).await.unwrap();

    assert_eq!(
        records
            .iter()
            .map(|record| record.bucket.id)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    let asked: Vec<u64> = seen
        .borrow()
        .iter()
        .map(|data| {
            QueryBucketsByOrganizationRequest::decode(data.as_slice())
                .unwrap()
                .organization_id
        })
        .collect();
    assert_eq!(asked, [8, 8]);
}

#[scenario]
async fn an_entry_without_a_bucket_is_unreadable() {
    let world = ExampleWorld::new();
    answer_query(&world, xs3::BUCKETS.path(), Rc::default(), |_| {
        query_value(&QueryBucketsResponse {
            entries: vec![BucketEntry::default()],
            pagination: None,
        })
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let found = xs3::buckets(&chain).await;

    let Err(ChainError::Failed(failure)) = found else {
        panic!("{found:?}");
    };
    assert_eq!(failure.code, "node_answer_unreadable");
}

#[scenario]
async fn the_replicas_of_a_bucket_are_asked_with_its_id() {
    let world = ExampleWorld::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    answer_query(&world, xs3::REPLICAS.path(), seen.clone(), |_| {
        query_value(&QueryReplicasResponse {
            replicas: vec![
                Replica {
                    bucket_id: 6,
                    voting_since: 1,
                    ..Default::default()
                },
                Replica {
                    bucket_id: 6,
                    voting_since: 2,
                    ..Default::default()
                },
            ],
        })
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let replicas = xs3::replicas(&chain, 6).await.unwrap();

    assert_eq!(
        replicas
            .iter()
            .map(|replica| replica.voting_since)
            .collect::<Vec<_>>(),
        [1, 2]
    );
    assert_eq!(
        QueryReplicasRequest::decode(seen.borrow()[0].as_slice())
            .unwrap()
            .bucket_id,
        6
    );
}

#[scenario]
async fn the_replicas_of_a_provider_are_read_on_every_page_with_its_address() {
    let world = ExampleWorld::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    answer_query(
        &world,
        xs3::REPLICAS_BY_PROVIDER.path(),
        seen.clone(),
        |data| {
            let request = QueryReplicasByProviderRequest::decode(data).unwrap();
            let first = page_key(request.pagination).is_empty();
            query_value(&QueryReplicasByProviderResponse {
                replicas: vec![Replica {
                    bucket_id: if first { 4 } else { 5 },
                    ..Default::default()
                }],
                pagination: page_after(if first { b"next" } else { b"" }),
            })
        },
    );
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();
    let provider = substitute_public_key("bob").address();

    let replicas = xs3::replicas_by_provider(&chain, &provider).await.unwrap();

    assert_eq!(
        replicas
            .iter()
            .map(|replica| replica.bucket_id)
            .collect::<Vec<_>>(),
        [4, 5]
    );
    let asked: Vec<String> = seen
        .borrow()
        .iter()
        .map(|data| {
            QueryReplicasByProviderRequest::decode(data.as_slice())
                .unwrap()
                .provider
        })
        .collect();
    assert_eq!(asked, [provider.to_string(), provider.to_string()]);
}

/// The chain answers `WrappedKeys` of a bucket before its first key with a value, not with
/// none: `0a 00`, the field 1 as an empty message (`keys_test.go`).
#[scenario]
async fn the_wrapped_keys_before_the_first_key_are_epoch_0_and_no_keys() {
    let world = ExampleWorld::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    answer_query(&world, xs3::WRAPPED_KEYS.path(), seen.clone(), |data| {
        match QueryWrappedKeysRequest::decode(data).unwrap().bucket_id {
            5 => raw_value(&[0x0a, 0x00]),
            6 => raw_value(&[]),
            _ => query_value(&QueryWrappedKeysResponse {
                wrapped_keys: Some(WrappedKeys {
                    epoch: 3,
                    wrapped_keys: vec![WrappedKey::default()],
                }),
            }),
        }
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let before = xs3::wrapped_keys(&chain, 5).await.unwrap();
    let nothing = xs3::wrapped_keys(&chain, 6).await.unwrap();
    let after = xs3::wrapped_keys(&chain, 7).await.unwrap();

    assert_eq!((before.epoch, before.wrapped_keys.len()), (0, 0));
    assert_eq!((nothing.epoch, nothing.wrapped_keys.len()), (0, 0));
    assert_eq!((after.epoch, after.wrapped_keys.len()), (3, 1));
    let asked: Vec<u64> = seen
        .borrow()
        .iter()
        .map(|data| {
            QueryWrappedKeysRequest::decode(data.as_slice())
                .unwrap()
                .bucket_id
        })
        .collect();
    assert_eq!(asked, [5, 6, 7]);
}

#[scenario]
async fn the_funds_of_an_organization_have_no_default() {
    let world = ExampleWorld::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    answer_query(
        &world,
        xs3::ORGANIZATION_FUNDS.path(),
        seen.clone(),
        |data| match QueryOrganizationFundsRequest::decode(data)
            .unwrap()
            .organization_id
        {
            8 => query_value(&QueryOrganizationFundsResponse {
                funds: Some(BucketFunds::default()),
            }),
            _ => query_value(&QueryOrganizationFundsResponse { funds: None }),
        },
    );
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let funds = xs3::organization_funds(&chain, 8).await;
    let missing = xs3::organization_funds(&chain, 9).await;

    assert_eq!(funds.unwrap(), BucketFunds::default());
    let Err(ChainError::Failed(failure)) = missing else {
        panic!("{missing:?}");
    };
    assert_eq!(failure.code, "node_answer_unreadable");
    let asked: Vec<u64> = seen
        .borrow()
        .iter()
        .map(|data| {
            QueryOrganizationFundsRequest::decode(data.as_slice())
                .unwrap()
                .organization_id
        })
        .collect();
    assert_eq!(asked, [8, 9]);
}

#[scenario]
async fn the_params_are_read_and_an_answer_without_them_is_unreadable() {
    let world = ExampleWorld::new();
    let present = Rc::new(Cell::new(true));
    let switch = present.clone();
    answer_query(&world, xs3::PARAMS.path(), Rc::default(), move |_| {
        query_value(&QueryParamsResponse {
            params: switch.get().then(|| Params {
                max_recipients: 9,
                ..Default::default()
            }),
        })
    });
    let call = localnet_call(&world);
    let chain = call.ports.chain.reading();

    let params = xs3::params(&chain).await.unwrap();
    present.set(false);
    let missing = xs3::params(&chain).await;

    assert_eq!(params.max_recipients, 9);
    let Err(ChainError::Failed(failure)) = missing else {
        panic!("{missing:?}");
    };
    assert_eq!(failure.code, "node_answer_unreadable");
}
