//! Scenarios of the router `identity` through the call flow, on the substitute ports of the
//! world of the examples. Every scenario runs natively and as WASM from this one source:
//! `bin/test-scenarios.sh routers/x-router-identity`.
//!
//! - every example gives its response;
//! - `identity create` without a key is `key_required` (T-7), and a key the signer does not hold
//!   is `key_not_found`;
//! - without anybody to ask it is `consent_required` and nothing is sent; a person who sees the
//!   plan and says yes creates the identity, one who says no changes nothing;
//! - a taken name is `name_taken`, and a key that acts for an identity already
//!   `active_key_in_use`, before anything is signed;
//! - a transaction no block takes is `tx_not_included` with its effects;
//! - a missing identity is `identity_not_found`.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};
use x_core::{Cancellation, KeyLabel};
use x_flow::{
    CallFlow, CallOptions, Consent, ConsentAnswer, ConsentQuestion, PersonAtHost, example_calls,
};
use x_ports_substitute::ExampleWorld;
use x_router_identity::XIdentityRouter;
use x_scenario::scenario;

fn flow_on(world: &ExampleWorld) -> CallFlow {
    CallFlow::new(world.simple_ports(), world.networks()).mount::<XIdentityRouter>()
}

fn options(operation_id: &str, request: Value, key: Option<&str>, consent: Consent) -> CallOptions {
    CallOptions {
        operation_id: operation_id.to_owned(),
        request,
        network: Some(ExampleWorld::NETWORK.to_owned()),
        key: key.map(|label| KeyLabel::parse(label).unwrap()),
        cancellation: Cancellation::new(),
        person: PersonAtHost {
            show_who_acts: None,
            consent,
        },
    }
}

fn create(name: &str, key: Option<&str>, consent: Consent) -> CallOptions {
    options(
        "identity.command.create",
        json!({"name": name}),
        key,
        consent,
    )
}

/// A person who answers `answer` and keeps the plan they saw.
fn person_answering(answer: ConsentAnswer) -> (Consent, Rc<RefCell<Option<ConsentQuestion>>>) {
    let seen = Rc::new(RefCell::new(None));
    let keeps = seen.clone();
    let consent = Consent::Ask(Box::new(move |question| {
        *keeps.borrow_mut() = Some(question);

        Box::pin(async move { answer })
    }));

    (consent, seen)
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
async fn a_creation_without_a_key_or_with_a_key_nobody_holds_is_refused() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let without = flow
        .call(create("beta-team", None, Consent::GivenInAdvance))
        .await
        .unwrap_err();
    let unknown = flow
        .call(create("beta-team", Some("carol"), Consent::GivenInAdvance))
        .await
        .unwrap_err();

    assert_eq!(without.code, "key_required");
    assert_eq!(unknown.code, "key_not_found");
    assert!(world.network.calls().is_empty());
}

#[scenario]
async fn a_creation_with_nobody_to_ask_changes_nothing() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let refused = flow
        .call(create("beta-team", Some("bob"), Consent::NobodyToAsk))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "consent_required");
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

#[scenario]
async fn a_person_who_sees_the_plan_and_consents_creates_the_identity() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let (consent, seen) = person_answering(ConsentAnswer::Given);

    let created = flow
        .call(create("beta-team", Some("bob"), consent))
        .await
        .unwrap();

    let question = seen.borrow().clone().unwrap();
    assert_eq!(question.plan_id, "identity.query.create");
    assert_eq!(
        question.plan["name_price"],
        json!({"denom": "uakt", "amount": "5000000"})
    );
    assert_eq!(created["id"], json!("2"));
    let shown = flow
        .call(options(
            "identity.query.show",
            json!({"name": "beta-team"}),
            None,
            Consent::NobodyToAsk,
        ))
        .await
        .unwrap();
    assert_eq!(shown["identity"]["status"], json!("enabled"));
}

#[scenario]
async fn a_person_who_refuses_changes_nothing() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let (consent, _) = person_answering(ConsentAnswer::Refused);

    let refused = flow
        .call(create("beta-team", Some("bob"), consent))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "consent_refused");
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

#[scenario]
async fn a_taken_name_is_refused_before_anything_is_signed() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let refused = flow
        .call(create("acme", Some("alice"), Consent::GivenInAdvance))
        .await
        .unwrap_err();

    assert_eq!(
        (refused.code.as_str(), refused.error_type.as_str()),
        ("name_taken", "conflict")
    );
    assert!(refused.effects.is_empty());
}

#[scenario]
async fn a_transaction_no_block_takes_carries_its_effects() {
    let world = ExampleWorld::new();
    world.node.set_looks_before_inclusion(u32::MAX);
    let flow = flow_on(&world);

    let refused = flow
        .call(create("beta-team", Some("bob"), Consent::GivenInAdvance))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "tx_not_included");
    let kinds: Vec<&Value> = refused
        .effects
        .iter()
        .map(|effect| &effect["kind"])
        .collect();
    assert_eq!(kinds, [&json!("command_sent"), &json!("tx_broadcast")]);
}

#[scenario]
async fn a_missing_identity_is_identity_not_found() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let refused = flow
        .call(options(
            "identity.query.show",
            json!({"name": "nobody"}),
            None,
            Consent::NobodyToAsk,
        ))
        .await
        .unwrap_err();

    assert_eq!(
        (refused.code.as_str(), refused.error_type.as_str()),
        ("identity_not_found", "not_found")
    );
}

#[scenario]
async fn a_key_that_acts_for_an_identity_cannot_be_the_active_key_of_another() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let refused = flow
        .call(create("gamma-team", Some("alice"), Consent::GivenInAdvance))
        .await
        .unwrap_err();

    assert_eq!(
        (refused.code.as_str(), refused.error_type.as_str()),
        ("active_key_in_use", "conflict")
    );
    assert!(world.network.calls().iter().all(|call| !call.changing));
}
