//! Scenarios of the router `service` through the call flow, on the substitute ports of the
//! world of the examples. Every scenario runs natively and as WASM from this one source:
//! `bin/test-scenarios.sh routers/x-router-service`.
//!
//! - every example gives its response;
//! - a key that is not the identity's active key is `not_active_key`, before anything is signed;
//! - a taken address is `service_name_taken`, a malformed one `service_address_invalid`, a hash
//!   that is no SHA-256 `capabilities_hash_invalid`;
//! - a service created is listed and shown afterwards;
//! - a missing service is `service_not_found`, a missing identity `identity_not_found`.

use serde_json::{Value, json};
use x_core::{Cancellation, KeyLabel};
use x_flow::{CallFlow, CallOptions, Consent, PersonAtHost, example_calls};
use x_ports_substitute::ExampleWorld;
use x_router_service::XServiceRouter;
use x_scenario::scenario;

const HASH: &str = "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae";

fn flow_on(world: &ExampleWorld) -> CallFlow {
    CallFlow::new(world.simple_ports(), world.networks()).mount::<XServiceRouter>()
}

fn options(operation_id: &str, request: Value, key: Option<&str>) -> CallOptions {
    CallOptions {
        operation_id: operation_id.to_owned(),
        request,
        network: Some(ExampleWorld::NETWORK.to_owned()),
        key: key.map(|label| KeyLabel::parse(label).unwrap()),
        cancellation: Cancellation::new(),
        person: PersonAtHost {
            show_who_acts: None,
            consent: Consent::GivenInAdvance,
        },
    }
}

fn create(address: &str, hash: &str, key: &str) -> CallOptions {
    let request = json!({"address": address, "kind": "xagent", "capabilities_hash": hash});

    options("service.command.create", request, Some(key))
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
async fn a_key_that_is_not_the_active_key_signs_nothing() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let refused = flow
        .call(create("acme:agent", HASH, "bob"))
        .await
        .unwrap_err();

    assert_eq!(
        (refused.code.as_str(), refused.error_type.as_str()),
        ("not_active_key", "forbidden")
    );
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

#[scenario]
async fn a_wrong_request_is_refused_before_anything_is_signed() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let taken = flow
        .call(create("acme:public", HASH, "alice"))
        .await
        .unwrap_err();
    let malformed = flow.call(create("acme", HASH, "alice")).await.unwrap_err();
    let no_hash = flow
        .call(create("acme:agent", "abc", "alice"))
        .await
        .unwrap_err();
    let no_identity = flow
        .call(create("nobody:agent", HASH, "alice"))
        .await
        .unwrap_err();

    assert_eq!(taken.code, "service_name_taken");
    assert_eq!(malformed.code, "service_address_invalid");
    assert_eq!(no_hash.code, "capabilities_hash_invalid");
    assert_eq!(no_identity.code, "identity_not_found");
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

#[scenario]
async fn a_service_created_is_listed_and_shown() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    flow.call(create("acme:agent", HASH, "alice"))
        .await
        .unwrap();
    let listed = flow
        .call(options(
            "service.query.list",
            json!({"identity": "acme"}),
            None,
        ))
        .await
        .unwrap();
    let shown = flow
        .call(options(
            "service.query.show",
            json!({"address": "acme:agent"}),
            None,
        ))
        .await
        .unwrap();

    let addresses: Vec<&Value> = listed["services"]
        .as_array()
        .unwrap()
        .iter()
        .map(|service| &service["address"])
        .collect();
    assert_eq!(addresses, [&json!("acme:public"), &json!("acme:agent")]);
    assert_eq!(shown["service"]["kind"], json!("xagent"));
    assert_eq!(shown["service"]["capabilities_hash"], json!(HASH));
}

#[scenario]
async fn a_missing_service_and_a_missing_identity_are_refused() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let service = flow
        .call(options(
            "service.query.show",
            json!({"address": "acme:nothing"}),
            None,
        ))
        .await
        .unwrap_err();
    let identity = flow
        .call(options(
            "service.query.list",
            json!({"identity": "nobody"}),
            None,
        ))
        .await
        .unwrap_err();

    assert_eq!(service.code, "service_not_found");
    assert_eq!(identity.code, "identity_not_found");
}
