//! Scenarios of the router `account` through the call flow, on the substitute ports of the
//! world of the examples. Every scenario runs natively and as WASM from this one source:
//! `bin/test-scenarios.sh routers/x-router-account`.
//!
//! - every example gives its response;
//! - an address that never received anything is `account_not_found`, and a text that is no
//!   address of Aura is `address_invalid` before the chain is asked.

use serde_json::json;
use x_core::Cancellation;
use x_flow::{CallFlow, CallOptions, PersonAtHost, example_calls};
use x_ports_substitute::ExampleWorld;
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
