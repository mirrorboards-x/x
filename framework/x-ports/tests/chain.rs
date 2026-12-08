//! The chain port on the substitute simple ports (x-spec, chapter "Łańcuch"): the node's status,
//! a typed query and its refusal, and a transaction from the check of the chain id to its block,
//! with the effects it reports. Natively and as WASM: `bin/test-scenarios.sh framework/x-ports chain`.

use aura_chain_sdk::aura::identity::v1::{
    MsgCreateIdentity, MsgCreateIdentityResponse, QueryIdentityByNameRequest,
    QueryIdentityByNameResponse,
};
use serde_json::json;
use x_core::network::LOCALNET;
use x_core::{Actor, CallContext, CallContextOptions, Cancellation, KeyLabel, Network};
use x_ports::chain::{ChainError, QueryMethod, TxMessage};
use x_ports::port_set::PortSet;
use x_ports_substitute::ExampleWorld;
use x_ports_substitute::signer::substitute_public_key;
use x_scenario::scenario;

const IDENTITY_BY_NAME: QueryMethod<QueryIdentityByNameRequest, QueryIdentityByNameResponse> =
    QueryMethod::new("/aura.identity.v1.Query/IdentityByName");

fn context_of(key: Option<&str>) -> CallContext {
    CallContext::new(CallContextOptions {
        network: Network::built_in(LOCALNET),
        actor: key.map(|label| Actor {
            label: KeyLabel::parse(label).unwrap(),
            public_key: substitute_public_key(label),
        }),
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

#[scenario]
async fn the_status_names_the_chain_and_its_height() {
    let world = ExampleWorld::new();
    let ports = PortSet::new(world.simple_ports());

    let status = ports
        .chain
        .reading()
        .status(&context_of(None))
        .await
        .unwrap();

    assert_eq!(
        (status.chain_id.as_str(), status.height),
        ("aura-local-1", 1200)
    );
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
        .query(&context_of(None), IDENTITY_BY_NAME, &request)
        .await;

    let Err(ChainError::Refused(refusal)) = found else {
        panic!("a missing identity was {found:?}");
    };
    assert!(refusal.is_not_found(), "{refusal:?}");
}

#[scenario]
async fn a_transaction_is_signed_sent_and_taken_by_a_block() {
    let world = ExampleWorld::new();
    let ports = PortSet::new(world.simple_ports());
    let context = context_of(Some("alice"));

    let submitted = ports
        .chain
        .submit(&context, vec![create("beta-team", "alice")])
        .await
        .unwrap();
    let response: MsgCreateIdentityResponse = submitted.response(0).unwrap();

    assert_eq!(response.identity_id, 2);
    assert_eq!(submitted.height, 1201);
    assert_eq!(submitted.gas_wanted, 150_000);
    assert_eq!(submitted.fee.amount.as_str(), "3750");
    let alice = substitute_public_key("alice").address();
    assert_eq!(world.node.account(&alice).unwrap().sequence, 4);
    let kinds: Vec<_> = context.effects().iter().map(|effect| effect.kind).collect();
    assert_eq!(kinds, ["command_sent", "tx_broadcast"]);
}

#[scenario]
async fn a_node_of_another_chain_is_refused_before_anything_is_signed() {
    let world = ExampleWorld::new();
    world.node.set_chain_id("aura-other-1");
    let ports = PortSet::new(world.simple_ports());
    let context = context_of(Some("alice"));

    let refused = ports
        .chain
        .submit(&context, vec![create("beta-team", "alice")])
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
            &context_of(Some("carol")),
            vec![create("carol-team", "carol")],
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

    let refused = ports
        .chain
        .submit(&context_of(Some("alice")), vec![create("acme", "alice")])
        .await;

    let Err(ChainError::Refused(refusal)) = refused else {
        panic!("a taken name gave {refused:?}");
    };
    assert!(refusal.is("identity", 4), "{refusal:?}");
}

#[scenario]
async fn a_transaction_no_block_takes_ends_with_tx_not_included_and_its_effect() {
    let world = ExampleWorld::new();
    world.node.set_looks_before_inclusion(u32::MAX);
    let ports = PortSet::new(world.simple_ports());
    let context = context_of(Some("alice"));

    let refused = ports
        .chain
        .submit(&context, vec![create("beta-team", "alice")])
        .await;

    let failure: x_core::Failure = refused.unwrap_err().into();
    assert_eq!(failure.code, "tx_not_included");
    let broadcast = context.effects_as_json().pop().unwrap();
    assert_eq!(broadcast["kind"], json!("tx_broadcast"));
    assert_eq!(broadcast["network"], json!("localnet"));
}
