//! Scenarios of the router `chain` through the call flow, on the substitute ports of the world
//! of the examples. Every scenario runs natively and as WASM from this one source:
//! `bin/test-scenarios.sh routers/x-router-chain`.
//!
//! - every example gives its response;
//! - `chain status` needs a network, and refuses one the host does not know.

use serde_json::json;
use x_core::Cancellation;
use x_flow::{CallFlow, CallOptions, PersonAtHost, example_calls};
use x_ports_substitute::ExampleWorld;
use x_router_chain::XChainRouter;
use x_scenario::scenario;

fn flow_on(world: &ExampleWorld) -> CallFlow {
    CallFlow::new(world.simple_ports(), world.networks()).mount::<XChainRouter>()
}

fn status_on(network: Option<&str>) -> CallOptions {
    CallOptions {
        operation_id: "chain.query.status".to_owned(),
        request: json!({}),
        network: network.map(str::to_owned),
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
async fn the_status_needs_a_network_the_host_knows() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let without = flow.call(status_on(None)).await.unwrap_err();
    let unknown = flow.call(status_on(Some("mainnet"))).await.unwrap_err();

    assert_eq!(without.code, "network_required");
    assert_eq!(unknown.code, "network_unknown");
}
