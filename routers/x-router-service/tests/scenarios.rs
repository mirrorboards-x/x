//! Scenarios of the router `service` through the call flow, on the substitute ports of the
//! world of the examples. Every scenario runs natively and as WASM from this one source:
//! `bin/test-scenarios.sh routers/x-router-service`.
//!
//! - every example gives its response;
//! - a key that is not the identity's active key is `not_active_key`, before anything is signed;
//! - a taken address is `service_name_taken`, a malformed one `service_address_invalid`, a hash
//!   that is no SHA-256 `capabilities_hash_invalid`;
//! - a service created is listed and shown afterwards;
//! - a missing service is `service_not_found`, a missing identity `identity_not_found`;
//! - the chain's refusals map to the router's codes as the chain gives them: a kind the chain
//!   takes not (its `ValidateBasic` in the simulation, `sdk` 6) is `kind_invalid`, an address
//!   the simulation finds taken `service_name_taken`;
//! - a plan whose fee changed after the person saw it signs nothing;
//! - a list follows its pages to the end.

use std::rc::Rc;

use serde_json::{Value, json};
use x_core::network::LOCALNET;
use x_core::{Cancellation, KeyLabel, Network};
use x_flow::{CallFlow, CallOptions, Consent, ConsentAnswer, PersonAtHost, example_calls};
use x_ports::network::HttpAnswer;
use x_ports_substitute::network::{ReceivedCall, ServerAnswer, SubstituteServer};
use x_ports_substitute::{ExampleWorld, SubstituteNode};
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
    let bob = x_ports_substitute::signer::substitute_public_key("bob").address();
    assert!(refused.message.contains(bob.as_str()), "{refused:?}");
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

/// A node whose every `ServiceByAddress` answers "not found", so the router's own check passes
/// and the chain refuses in the simulation.
struct AddressesLookFree(Rc<SubstituteNode>);

impl SubstituteServer for AddressesLookFree {
    fn answer(&self, call: &ReceivedCall) -> ServerAnswer {
        let parsed: Value = serde_json::from_slice(&call.body).unwrap();
        if parsed["params"]["path"] != "/aura.service.v1.Query/ServiceByAddress" {
            return self.0.answer(call);
        }

        let response = json!({
            "code": 22, "log": "address: service not found: key not found", "info": "",
            "index": "0", "key": null, "value": null, "proofOps": null, "height": "1200",
            "codespace": "sdk",
        });
        let body = json!({"jsonrpc": "2.0", "id": 1, "result": {"response": response}});

        ServerAnswer::Answer(HttpAnswer {
            status: 200,
            body: serde_json::to_vec(&body).unwrap(),
        })
    }
}

#[scenario]
async fn a_kind_the_chain_takes_not_is_kind_invalid() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let request = json!({"address": "acme:agent", "kind": "bogus", "capabilities_hash": HASH});

    let refused = flow
        .call(options("service.command.create", request, Some("alice")))
        .await
        .unwrap_err();

    assert_eq!(
        (refused.code.as_str(), refused.error_type.as_str()),
        ("kind_invalid", "bad_request")
    );
    assert!(refused.message.contains("is not one of"), "{refused:?}");
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

#[scenario]
async fn an_address_the_simulation_finds_taken_is_service_name_taken() {
    let world = ExampleWorld::new();
    let rpc = Network::built_in(LOCALNET).unwrap().rpc;
    world
        .network
        .place(&rpc, Rc::new(AddressesLookFree(world.node.clone())));
    let flow = flow_on(&world);

    let refused = flow
        .call(create("acme:public", HASH, "alice"))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "service_name_taken");
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

#[scenario]
async fn a_plan_whose_fee_changed_after_the_person_saw_it_signs_nothing() {
    let world = ExampleWorld::new();
    world
        .node
        .script_simulated_gas(vec![100_000, 100_000, 10_000_000]);
    let flow = flow_on(&world);
    let mut call = create("acme:agent", HASH, "alice");
    call.person.consent = Consent::Ask(Box::new(|_question| {
        Box::pin(async { ConsentAnswer::Given })
    }));

    let refused = flow.call(call).await.unwrap_err();

    assert_eq!(refused.code, "plan_changed");
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

#[scenario]
async fn a_list_follows_its_pages_to_the_end() {
    let world = ExampleWorld::new();
    for index in 0..150 {
        world
            .aura
            .add_service("acme", &format!("agent-{index:03}"), "xagent", &[7; 32]);
    }
    let flow = flow_on(&world);

    let listed = flow
        .call(options(
            "service.query.list",
            json!({"identity": "acme"}),
            None,
        ))
        .await
        .unwrap();

    let services = listed["services"].as_array().unwrap();
    assert_eq!(services.len(), 151);
    assert_eq!(services[150]["address"], json!("acme:agent-149"));
}
