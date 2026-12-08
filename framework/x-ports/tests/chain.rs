//! The chain port on the substitute simple ports (x-spec, chapter "Łańcuch"): the check of the
//! node's chain id before any call, the node's status, typed queries and their pages, accounts
//! of every type, a strict reading of the node's answers, and a transaction from its signature
//! with the fee given to its block, signed by a key the call names whose label the operation
//! passes, with the effects it reports on every outcome and, after its broadcast, an error whose
//! outcome is unknown. Natively and as WASM: `bin/test-scenarios.sh framework/x-ports
//! chain`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aura_chain_sdk::aura::identity::v1::{
    MsgCreateIdentity, MsgCreateIdentityResponse, QueryIdentityByNameRequest,
    QueryIdentityByNameResponse,
};
use aura_chain_sdk::cosmos::bank::v1beta1::{QueryAllBalancesRequest, QueryAllBalancesResponse};
use aura_chain_sdk::cosmos::tx::v1beta1::{AuthInfo, TxRaw};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use prost::Message as _;
use serde_json::{Value, json};
use x_core::network::LOCALNET;
use x_core::{
    CallContext, CallContextOptions, Cancellation, Coin, DecimalString, KeyLabel, NamedKey, Network,
};
use x_ports::chain::{AccountType, ChainError, Estimate, QueryMethod, RegisteredError, TxMessage};
use x_ports::network::HttpAnswer;
use x_ports::port_set::PortSet;
use x_ports_substitute::chain_node::NodeAccount;
use x_ports_substitute::network::{ReceivedCall, ServerAnswer, SubstituteServer};
use x_ports_substitute::signer::substitute_public_key;
use x_ports_substitute::{ExampleWorld, SubstituteNode};
use x_scenario::scenario;

const IDENTITY_BY_NAME: QueryMethod<QueryIdentityByNameRequest, QueryIdentityByNameResponse> =
    QueryMethod::new("/aura.identity.v1.Query/IdentityByName");

const ALL_BALANCES: QueryMethod<QueryAllBalancesRequest, QueryAllBalancesResponse> =
    QueryMethod::new("/cosmos.bank.v1beta1.Query/AllBalances");

/// The identity module's errors as a router lists them.
const IDENTITY_ERRORS: &[RegisteredError] = &[
    RegisteredError {
        codespace: "identity",
        code: 2,
        description: "identity not found",
    },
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
    }
}

/// The context of a call on the localnet that names the test keys `alice`, `bob` and `carol`
/// beside no acting key: the chain port signs with the key whose label the operation passes.
fn localnet_context() -> CallContext {
    CallContext::new(CallContextOptions {
        network: Network::built_in(LOCALNET),
        actor: None,
        named_keys: vec![named("alice"), named("bob"), named("carol")],
        cancellation: Cancellation::new(),
    })
}

fn create(name: &str, key: &str) -> TxMessage {
    let address = substitute_public_key(key).address().to_string();

    TxMessage::of(&MsgCreateIdentity {
        control_key: address.clone(),
        name: name.to_owned(),
        active_key: address,
    })
}

/// The fee a plan showed: 150000 gas for 3750 uakt.
fn shown_fee() -> Estimate {
    Estimate {
        gas_used: 100_000,
        gas_wanted: 150_000,
        fee: Coin {
            denom: "uakt".to_owned(),
            amount: DecimalString::from(3_750_u64),
        },
    }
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
    let ports = PortSet::new(world.simple_ports());

    let status = ports
        .chain
        .reading()
        .status(&localnet_context())
        .await
        .unwrap();

    assert_eq!(
        (status.chain_id.as_str(), status.height),
        ("aura-local-1", 1200)
    );
}

#[scenario]
async fn a_node_of_another_chain_is_refused_before_any_call() {
    let world = ExampleWorld::new();
    world.node.set_chain_id("aura-other-1");
    let ports = PortSet::new(world.simple_ports());
    let chain = ports.chain.reading();
    let context = localnet_context();
    let request = QueryIdentityByNameRequest {
        name: "acme".to_owned(),
    };

    let status = chain.status(&context).await.unwrap_err();
    let query = chain.query(&context, IDENTITY_BY_NAME, &request).await;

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
    let ports = PortSet::new(world.simple_ports());
    let chain = ports.chain.reading();
    let request = QueryIdentityByNameRequest {
        name: "acme".to_owned(),
    };

    chain
        .query(&localnet_context(), IDENTITY_BY_NAME, &request)
        .await
        .unwrap();
    chain
        .query(&localnet_context(), IDENTITY_BY_NAME, &request)
        .await
        .unwrap();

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
    let ports = PortSet::new(world.simple_ports());
    let request = QueryIdentityByNameRequest {
        name: "nobody".to_owned(),
    };

    let found = ports
        .chain
        .reading()
        .query(&localnet_context(), IDENTITY_BY_NAME, &request)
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
    let ports = PortSet::new(world.simple_ports());

    let denoms = ports
        .chain
        .reading()
        .query_every_page(
            &localnet_context(),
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
    let ports = PortSet::new(world.simple_ports());
    let chain = ports.chain.reading();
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

        let account = chain
            .account(&localnet_context(), &address)
            .await
            .unwrap()
            .unwrap();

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
    let ports = PortSet::new(world.simple_ports());

    let submitted = ports
        .chain
        .submit(
            &localnet_context(),
            &label("bob"),
            vec![create("beta-team", "bob")],
            &shown_fee(),
        )
        .await
        .unwrap();

    assert_eq!(submitted.height, 1201);
    assert_eq!(world.node.account(&bob).unwrap().sequence, 1);
}

/// The context of a call acting as `alice` that names `bob` in a field of its request.
fn alice_naming_bob() -> CallContext {
    CallContext::new(CallContextOptions {
        network: Network::built_in(LOCALNET),
        actor: Some(named("alice")),
        named_keys: vec![named("bob")],
        cancellation: Cancellation::new(),
    })
}

/// The key that signs is the one whose label the operation passes, among the keys the call
/// names: a command may sign a second transaction with a key a field of its request names.
#[scenario]
async fn a_transaction_is_signed_by_the_named_key_the_operation_passes() {
    let world = ExampleWorld::new();
    let alice = substitute_public_key("alice").address();
    let bob = substitute_public_key("bob").address();
    let ports = PortSet::new(world.simple_ports());

    ports
        .chain
        .submit(
            &alice_naming_bob(),
            &label("bob"),
            vec![create("beta-team", "bob")],
            &shown_fee(),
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
    let ports = PortSet::new(world.simple_ports());
    let context = alice_naming_bob();

    let estimated = ports
        .chain
        .reading()
        .estimate(&context, &label("carol"), &[create("beta-team", "carol")])
        .await;
    let submitted = ports
        .chain
        .submit(
            &context,
            &label("carol"),
            vec![create("beta-team", "carol")],
            &shown_fee(),
        )
        .await;

    for refused in [estimated.map(|_| ()), submitted.map(|_| ())] {
        let Err(ChainError::Failed(failure)) = refused else {
            panic!("a key nobody named gave {refused:?}");
        };
        assert_eq!(failure.code, "key_not_named");
    }
    assert!(world.network.calls().is_empty());
    assert!(context.effects().is_empty());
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
    let ports = PortSet::new(world.simple_ports());
    let context = localnet_context();

    let refused = ports
        .chain
        .submit(
            &context,
            &label("bob"),
            vec![create("beta-team", "bob")],
            &shown_fee(),
        )
        .await;

    let Err(ChainError::Failed(failure)) = refused else {
        panic!("a module account gave {refused:?}");
    };
    assert_eq!(failure.code, "account_cannot_sign");
    assert!(context.effects().is_empty());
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
        let ports = PortSet::new(world.simple_ports());
        let request = QueryIdentityByNameRequest {
            name: "acme".to_owned(),
        };

        let read = ports
            .chain
            .reading()
            .query(&localnet_context(), IDENTITY_BY_NAME, &request)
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
    let ports = PortSet::new(world.simple_ports());
    let context = localnet_context();

    let submitted = ports
        .chain
        .submit(
            &context,
            &label("bob"),
            vec![create("beta-team", "bob")],
            &shown_fee(),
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
    assert_eq!(response.identity_id, 3);
    assert_eq!(submitted.height, 1201);
    assert_eq!(submitted.fee.amount.as_str(), "3750");
    let bob = substitute_public_key("bob").address();
    assert_eq!(world.node.account(&bob).unwrap().sequence, 1);
    assert_eq!(effect_kinds(&context), ["command_sent", "tx_broadcast"]);
}

#[scenario]
async fn a_node_of_another_chain_is_refused_before_anything_is_signed() {
    let world = ExampleWorld::new();
    world.node.set_chain_id("aura-other-1");
    let ports = PortSet::new(world.simple_ports());
    let context = localnet_context();

    let refused = ports
        .chain
        .submit(
            &context,
            &label("alice"),
            vec![create("beta-team", "alice")],
            &shown_fee(),
        )
        .await;

    let Err(ChainError::Failed(failure)) = refused else {
        panic!("another chain gave {refused:?}");
    };
    assert_eq!(failure.code, "chain_id_mismatch");
    assert!(context.effects().is_empty());
}

#[scenario]
async fn a_key_without_an_account_is_refused() {
    let world = ExampleWorld::new();
    let ports = PortSet::new(world.simple_ports());

    let refused = ports
        .chain
        .submit(
            &localnet_context(),
            &label("carol"),
            vec![create("carol-team", "carol")],
            &shown_fee(),
        )
        .await;

    let Err(ChainError::Failed(failure)) = refused else {
        panic!("a key without an account gave {refused:?}");
    };
    assert_eq!(failure.code, "account_not_found");
}

#[scenario]
async fn a_refusal_in_the_block_comes_back_with_its_codespace() {
    let world = ExampleWorld::new();
    let ports = PortSet::new(world.simple_ports());
    let context = localnet_context();

    let refused = ports
        .chain
        .submit(
            &context,
            &label("alice"),
            vec![create("acme", "alice")],
            &shown_fee(),
        )
        .await;

    let Err(ChainError::Refused(refusal)) = refused else {
        panic!("a taken name gave {refusal:?}", refusal = refused);
    };
    assert!(refusal.is("identity", 4), "{refusal:?}");
    assert_eq!(
        refusal.log,
        "failed to execute message; message index: 0: \"acme\": name taken"
    );
    assert_eq!(effect_kinds(&context), ["command_sent", "tx_broadcast"]);
}

#[scenario]
async fn a_simulation_refuses_as_the_chain_does() {
    let world = ExampleWorld::new();
    let ports = PortSet::new(world.simple_ports());

    let refused = ports
        .chain
        .reading()
        .estimate(
            &localnet_context(),
            &label("alice"),
            &[create("acme", "alice")],
        )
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
    let ports = PortSet::new(world.simple_ports());
    let context = localnet_context();

    let refused = ports
        .chain
        .submit(
            &context,
            &label("bob"),
            vec![create("beta-team", "bob")],
            &shown_fee(),
        )
        .await;

    let Err(ChainError::Refused(refusal)) = refused else {
        panic!("a refusing check gave {refused:?}");
    };
    assert!(refusal.is("sdk", 32), "{refusal:?}");
    assert_eq!(effect_kinds(&context), ["command_sent"]);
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
    let ports = PortSet::new(world.simple_ports());
    let context = localnet_context();

    let refused = ports
        .chain
        .submit(
            &context,
            &label("bob"),
            vec![create("beta-team", "bob")],
            &shown_fee(),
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
    assert_eq!(effect_kinds(&context), ["command_sent"]);
    assert!(world.node.delivered_fees().is_empty());
    assert_eq!(world.node.account(&bob).unwrap().sequence, 0);
}

/// The fee leaves the payer's balance in the block, before the messages, which take what they
/// cost: the name's price and the deposit of an identity.
#[scenario]
async fn a_block_takes_the_fee_and_what_the_messages_cost() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    let ports = PortSet::new(world.simple_ports());

    ports
        .chain
        .submit(
            &localnet_context(),
            &label("bob"),
            vec![create("beta-team", "bob")],
            &shown_fee(),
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
        let ports = PortSet::new(world.simple_ports());
        let context = localnet_context();

        let refused = ports
            .chain
            .submit(
                &context,
                &label("bob"),
                vec![create("beta-team", "bob")],
                &shown_fee(),
            )
            .await;

        let failure: x_core::Failure = refused.unwrap_err().into();
        assert_eq!(failure.code, code, "{outcome}");
        let broadcast = context.effects_as_json().pop().unwrap();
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
    let ports = PortSet::new(world.simple_ports());

    let submitted = ports
        .chain
        .submit(
            &localnet_context(),
            &label("bob"),
            vec![create("beta-team", "bob")],
            &shown_fee(),
        )
        .await
        .unwrap();

    assert_eq!(submitted.height, 1201);
    assert_eq!(looks.get(), 3);
}

#[scenario]
async fn a_transaction_no_block_takes_ends_with_tx_not_included_and_its_effect() {
    let world = ExampleWorld::new();
    world.node.set_looks_before_inclusion(u32::MAX);
    let ports = PortSet::new(world.simple_ports());
    let context = localnet_context();

    let refused = ports
        .chain
        .submit(
            &context,
            &label("bob"),
            vec![create("beta-team", "bob")],
            &shown_fee(),
        )
        .await;

    // Broadcast and not seen in a block: its outcome is unknown, and the error names its hash.
    let Err(ChainError::OutcomeUnknown { hash, failure }) = refused else {
        panic!("a transaction no block takes gave {refused:?}");
    };
    assert_eq!(failure.code, "tx_not_included");
    let broadcast = context.effects_as_json().pop().unwrap();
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
    let ports = PortSet::new(world.simple_ports());
    let context = localnet_context();

    let refused = ports
        .chain
        .submit(
            &context,
            &label("bob"),
            vec![create("beta-team", "bob")],
            &shown_fee(),
        )
        .await;

    let failure: x_core::Failure = refused.unwrap_err().into();
    assert_eq!(failure.code, "tx_not_included");
    assert!(
        failure.message.contains("did not answer in time"),
        "{failure:?}"
    );
    assert_eq!(effect_kinds(&context), ["command_sent", "tx_broadcast"]);
}
