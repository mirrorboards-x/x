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
//! - a missing identity is `identity_not_found`;
//! - the fee signed is the fee of the plan the person saw: a plan that changed since is
//!   `plan_changed` and nothing is sent; with consent in advance the command signs the fee of
//!   its own plan, simulated once;
//! - the chain's refusals map to the router's codes as the chain gives them: an invalid name
//!   in a query (`sdk` 18), a taken name in a simulation (`sdk` 6);
//! - a list follows its pages to the end.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};
use x_core::network::LOCALNET;
use x_core::{Cancellation, KeyLabel, Network};
use x_flow::{
    CallFlow, CallOptions, Consent, ConsentAnswer, ConsentQuestion, PersonAtHost, example_calls,
};
use x_ports::network::HttpAnswer;
use x_ports_substitute::network::{ReceivedCall, ServerAnswer, SubstituteServer};
use x_ports_substitute::signer::substitute_public_key;
use x_ports_substitute::{ExampleWorld, SubstituteNode};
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

/// A node whose every `IdentityByName` answers "not found", so the router's own check passes
/// and the chain refuses in the simulation.
struct NamesLookFree(Rc<SubstituteNode>);

impl SubstituteServer for NamesLookFree {
    fn answer(&self, call: &ReceivedCall) -> ServerAnswer {
        let parsed: Value = serde_json::from_slice(&call.body).unwrap();
        if parsed["params"]["path"] != "/aura.identity.v1.Query/IdentityByName" {
            return self.0.answer(call);
        }

        let response = json!({
            "code": 22, "log": "name: identity not found: key not found", "info": "",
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

fn changing_calls(world: &ExampleWorld) -> usize {
    world
        .network
        .calls()
        .iter()
        .filter(|call| call.changing)
        .count()
}

fn simulations(world: &ExampleWorld) -> usize {
    world
        .network
        .calls()
        .iter()
        .filter(|call| {
            let parsed: Value = serde_json::from_slice(&call.body).unwrap();
            parsed["params"]["path"] == "/cosmos.tx.v1beta1.Service/Simulate"
        })
        .count()
}

/// The plan the person saw is simulated once, Korea's check of its digest a second time and the
/// command's own plan a third: a fee that changed at the second or the third is `plan_changed`,
/// and nothing is sent.
#[scenario]
async fn a_plan_whose_fee_changed_after_the_person_saw_it_signs_nothing() {
    for script in [
        vec![100_000, 10_000_000],
        vec![100_000, 100_000, 10_000_000],
    ] {
        let world = ExampleWorld::new();
        world.node.script_simulated_gas(script.clone());
        let flow = flow_on(&world);
        let (consent, seen) = person_answering(ConsentAnswer::Given);

        let refused = flow
            .call(create("beta-team", Some("bob"), consent))
            .await
            .unwrap_err();

        assert_eq!(refused.code, "plan_changed", "{script:?}");
        assert_eq!(
            seen.borrow().as_ref().unwrap().plan["fee"],
            json!({"denom": "uakt", "amount": "3750"})
        );
        assert_eq!(changing_calls(&world), 0, "{script:?}");
        assert!(refused.effects.is_empty(), "{script:?}");
    }
}

#[scenario]
async fn the_fee_signed_is_the_fee_the_person_saw() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let (consent, seen) = person_answering(ConsentAnswer::Given);

    let created = flow
        .call(create("beta-team", Some("bob"), consent))
        .await
        .unwrap();

    let shown = seen.borrow().as_ref().unwrap().plan.clone();
    let [signed] = world.node.delivered_fees().try_into().unwrap();
    assert_eq!(json!(signed.amount[0].amount), shown["fee"]["amount"]);
    assert_eq!(json!(signed.gas_limit), shown["gas"]);
    assert_eq!(created["transaction"]["fee"], shown["fee"]);
}

#[scenario]
async fn consent_in_advance_signs_the_fee_of_the_command_s_own_plan_simulated_once() {
    let world = ExampleWorld::new();
    world.node.script_simulated_gas(vec![10_000_000]);
    let flow = flow_on(&world);

    let created = flow
        .call(create("beta-team", Some("bob"), Consent::GivenInAdvance))
        .await
        .unwrap();

    let [signed] = world.node.delivered_fees().try_into().unwrap();
    assert_eq!(simulations(&world), 1);
    assert_eq!(signed.gas_limit, 15_000_000);
    assert_eq!(signed.amount[0].amount, "375000");
    assert_eq!(created["transaction"]["fee"]["amount"], json!("375000"));
}

#[scenario]
async fn a_name_the_chain_takes_not_is_name_invalid() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let refused = flow
        .call(options(
            "identity.query.create",
            json!({"name": "BAD NAME"}),
            Some("bob"),
            Consent::NobodyToAsk,
        ))
        .await
        .unwrap_err();

    assert_eq!(
        (refused.code.as_str(), refused.error_type.as_str()),
        ("name_invalid", "bad_request")
    );
    assert!(
        refused.message.contains("is not a top-level name"),
        "{refused:?}"
    );
}

#[scenario]
async fn a_name_the_simulation_finds_taken_is_name_taken() {
    let world = ExampleWorld::new();
    let rpc = Network::built_in(LOCALNET).unwrap().rpc;
    world
        .network
        .place(&rpc, Rc::new(NamesLookFree(world.node.clone())));
    let flow = flow_on(&world);

    let refused = flow
        .call(create("acme", Some("bob"), Consent::GivenInAdvance))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "name_taken");
    assert_eq!(changing_calls(&world), 0);
}

#[scenario]
async fn a_list_follows_its_pages_to_the_end() {
    let world = ExampleWorld::new();
    let alice = substitute_public_key("alice").address();
    for index in 0..150 {
        let key = substitute_public_key(&format!("agent-{index}")).address();
        world
            .aura
            .add_identity(&format!("team-{index:03}"), &alice, &key);
    }
    let flow = flow_on(&world);

    let listed = flow
        .call(options(
            "identity.query.list",
            json!({"control_key": alice.to_string()}),
            None,
            Consent::NobodyToAsk,
        ))
        .await
        .unwrap();

    let identities = listed["identities"].as_array().unwrap();
    assert_eq!(identities.len(), 151);
    assert_eq!(identities[150]["name"], json!("team-149"));
}
