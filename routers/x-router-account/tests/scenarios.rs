//! Scenarios of the router `account` through the call flow, on the substitute ports of the
//! world of the examples. Every scenario runs natively and as WASM from this one source:
//! `bin/test-scenarios.sh routers/x-router-account`.
//!
//! - every example gives its response;
//! - an address that never received anything is `account_not_found`, and a text that is no
//!   address of Aura is `address_invalid` before the chain is asked;
//! - an account of every type shows its type, number and sequence: a module's and a vesting
//!   one too;
//! - an address in upper case is shown in lower case;
//! - the balances follow their pages to the end.

use serde_json::json;
use x_core::Cancellation;
use x_flow::{CallFlow, CallOptions, PersonAtHost, example_calls};
use x_ports::chain::AccountType;
use x_ports_substitute::ExampleWorld;
use x_ports_substitute::chain_node::NodeAccount;
use x_ports_substitute::signer::substitute_public_key;
use x_router_account::XAccountRouter;
use x_scenario::scenario;

fn flow_on(world: &ExampleWorld) -> CallFlow {
    CallFlow::new(world.simple_ports(), world.networks()).mount::<XAccountRouter>()
}

fn show(address: &str) -> CallOptions {
    CallOptions {
        operation_id: "account.query.show".to_owned(),
        request: json!({"address": address}),
        network: Some(ExampleWorld::NETWORK.to_owned()),
        key: None,
        cancellation: Cancellation::new(),
        person: PersonAtHost::nobody(),
    }
}

#[scenario]
async fn every_example_gives_its_response() {
    let operations = flow_on(&ExampleWorld::new()).operations();

    for example in example_calls(&operations) {
        let world = ExampleWorld::new();
        let flow = flow_on(&world);

        let options = example.options(ExampleWorld::NETWORK, ExampleWorld::KEY);
        let response = flow.call(options).await.unwrap();

        assert_eq!(
            response, example.response,
            "{} {}",
            example.operation_id, example.name
        );
    }
}

#[scenario]
async fn an_address_without_an_account_and_a_wrong_address_are_refused() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let carol = substitute_public_key("carol").address();

    let missing = flow.call(show(carol.as_str())).await.unwrap_err();
    let wrong = flow
        .call(show("cosmos1qypqxpq9qcrsszg2pvxq6rs0zqg3yyc5lzv7xu"))
        .await
        .unwrap_err();

    assert_eq!(
        (missing.code.as_str(), missing.error_type.as_str()),
        ("account_not_found", "not_found")
    );
    assert_eq!(wrong.code, "address_invalid");
}

#[scenario]
async fn an_account_of_every_type_shows_its_type() {
    let world = ExampleWorld::new();
    let types = [
        (AccountType::Module, "module"),
        (AccountType::ContinuousVesting, "continuous_vesting"),
        (AccountType::DelayedVesting, "delayed_vesting"),
        (AccountType::PeriodicVesting, "periodic_vesting"),
        (AccountType::PermanentLocked, "permanent_locked"),
    ];
    let flow = flow_on(&world);

    for (index, (account_type, name)) in types.into_iter().enumerate() {
        let address = substitute_public_key(&format!("holder-{index}")).address();
        world.node.set_account(
            &address,
            NodeAccount {
                account_type,
                account_number: 30,
                sequence: 2,
                balances: Vec::new(),
            },
        );

        let shown = flow.call(show(address.as_str())).await.unwrap();

        assert_eq!(shown["type"], json!(name));
        assert_eq!(
            (&shown["account_number"], &shown["sequence"]),
            (&json!("30"), &json!("2"))
        );
    }
}

#[scenario]
async fn an_address_in_upper_case_is_shown_in_lower_case() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let alice = substitute_public_key("alice").address();

    let shown = flow
        .call(show(&alice.as_str().to_uppercase()))
        .await
        .unwrap();

    assert_eq!(shown["address"], json!(alice.as_str()));
}

#[scenario]
async fn the_balances_follow_their_pages_to_the_end() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    let balances = (0..150)
        .map(|index| (format!("denom{index:03}"), 1))
        .collect();
    world
        .node
        .set_account(&bob, NodeAccount::base(8, 0, balances));
    let flow = flow_on(&world);

    let shown = flow.call(show(bob.as_str())).await.unwrap();

    let balances = shown["balances"].as_array().unwrap();
    assert_eq!(balances.len(), 150);
    assert_eq!(balances[149]["denom"], json!("denom149"));
}
