//! Scenarios of the router `key` through the call flow, on the substitute ports of the world of
//! the examples. Every scenario runs natively and as WASM from this one source:
//! `bin/test-scenarios.sh routers/x-router-key`.
//!
//! - every example gives its response;
//! - `key list` never reaches a network: a network named for it is refused, and so is a key.

use serde_json::json;
use x_core::{Cancellation, KeyLabel};
use x_flow::{CallFlow, CallOptions, PersonAtHost, example_calls};
use x_ports_substitute::ExampleWorld;
use x_router_key::XKeyRouter;
use x_scenario::scenario;

fn flow_on(world: &ExampleWorld) -> CallFlow {
    CallFlow::new(world.simple_ports(), world.networks()).mount::<XKeyRouter>()
}

fn list(network: Option<&str>, key: Option<&str>) -> CallOptions {
    CallOptions {
        operation_id: "key.query.list".to_owned(),
        request: json!({}),
        network: network.map(str::to_owned),
        key: key.map(|label| KeyLabel::parse(label).unwrap()),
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
async fn the_list_reaches_no_network_and_takes_no_key() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let listed = flow.call(list(None, None)).await.unwrap();
    let with_a_network = flow.call(list(Some("localnet"), None)).await.unwrap_err();
    let with_a_key = flow.call(list(None, Some("alice"))).await.unwrap_err();

    assert_eq!(listed["keys"].as_array().unwrap().len(), 4);
    assert_eq!(with_a_network.code, "network_not_taken");
    assert_eq!(with_a_key.code, "key_not_taken");
    assert!(world.network.calls().is_empty());
}
