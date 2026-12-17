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
//! - a list follows its pages to the end;
//! - a transaction is atomic: a first transaction whose transfer fails in the block, or which
//!   runs out of gas there, creates no identity and costs only its fee, which its error says
//!   with the identity's absence, and the plan's simulation, which runs the messages in order,
//!   refuses a transfer the creation leaves no funds for before anything is signed;
//! - an identity whose active key is the acting key is one transaction; another active key
//!   (a key of the signer named by its label) is funded in the first and accepts its offer in a
//!   second, signed by itself, with the gas the plan assumes times the network's adjustment,
//!   and pays exactly the planned fee;
//! - an active key that is no key label is `key_label_invalid` before anything is read, and a
//!   delegated key, even one that acts for the acting key, is `active_key_delegated` before
//!   anything is simulated or sent;
//! - the flow resolves the active key before anything is sent: `key_not_found` for one the
//!   signer does not hold and `key_for_another_chain` for one bound to another chain; the plan
//!   refuses the active key of another identity with `active_key_in_use`, and no key is asked
//!   to sign;
//! - `identity show` names the hosting account of the identity's organization;
//! - a plan of two transactions that changed since the person saw it signs nothing;
//! - Ctrl-C while the acting key is asked to sign the first transaction is `cancelled` with
//!   nothing broadcast and no identity;
//! - after the first transaction every error says what is known, that `x identity show` shows
//!   it and how to finish: the signer's refusal of the second is `active_key_not_accepted`, and
//!   so is the block's refusal, which says the acceptance's fee was taken from the active key; a
//!   simulation above the plan's assumption is `acceptance_gas_over_expected` with the active
//!   key never asked; Ctrl-C after the first block, during the second's simulation or while the
//!   active key is asked to sign is `cancelled`, with the second never broadcast and the offer
//!   still pending; and a transaction broadcast and not seen in a block keeps its
//!   `tx_not_included`, saying that the identity or the acceptance may be in a block;
//! - `identity key accept` accepts an active offer, a control offer, and both in one
//!   transaction, the active first; it skips an offer with the reason, so that offer no longer
//!   blocks the other: one whose issuer no longer controls the identity, an active offer to a key
//!   that is the active key of another identity, and a control offer in the mode `WHOLE` or
//!   `IDENTITY`, which `x identity transfer accept` accepts (X-46); without an offer this command
//!   accepts it is `key_offer_not_found`, listing the reasons;
//! - `identity key replace` funds the new key in a first transaction and replaces the key of the
//!   role in a second of several signers, the controller first: for the active role with
//!   `--replaced-key` the new key gives the delegations x gives of the current active key again,
//!   the allowance with what is left and no term, and the current key, signing third when it is
//!   not the controller, revokes them, leaving the rest and grants that end within the margin; a
//!   delegated key then acts for the new key, read from the chain. Without `--replaced-key`
//!   nothing moves and the plan says how to grant again. A control key's replacement is signed
//!   by the old and the new control key and moves nothing. `--replaced-key` of another key or
//!   for the control role is `replaced_key_invalid`; an acting key that is not the controller, a
//!   delegated or used new key, a new key that holds or gives a moved delegation, no funds, funds
//!   and fees beyond what the controller can spend, a missing identity and the control key of an
//!   owned identity are refused before anything is signed; after the funding, a simulation above
//!   the plan's assumption and a refusal of the second say that the new key holds its funds.

use std::cell::RefCell;
use std::rc::Rc;

use async_trait::async_trait;
use aura_chain_sdk::aura::identity::v1::TransferMode;
use korea_core::neutral::CallError;
use serde_json::{Value, json};
use x_core::network::LOCALNET;
use x_core::{Cancellation, Delegation, ErrorKind, Failure, KeyLabel, Network, PublicKey};
use x_flow::{
    CallFlow, CallOptions, Consent, ConsentAnswer, ConsentQuestion, PersonAtHost, example_calls,
    run_example,
};
use x_ports::network::HttpAnswer;
use x_ports::port_set::SimplePorts;
use x_ports::signer::{Approval, Approved, KeyInfo, Signer, SignerRead, SignsFor};
use x_ports_substitute::chain_node::NodeAccount;
use x_ports_substitute::network::{ReceivedCall, ServerAnswer, SubstituteServer};
use x_ports_substitute::signer::substitute_public_key;
use x_ports_substitute::{ExampleWorld, SubstituteNode, SubstituteSigner};
use x_router_identity::XIdentityRouter;
use x_router_identity::routes::_command::create::ACCEPTANCE_GAS_EXPECTED;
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

        run_example(&flow, &example, ExampleWorld::NETWORK, ExampleWorld::KEY)
            .await
            .unwrap();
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
    assert_eq!(created["id"], json!("4"));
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

/// A call of `identity create` acting as `key`, with `request`'s fields beside the name.
fn create_with(name: &str, key: &str, fields: Value, consent: Consent) -> CallOptions {
    let mut request = json!({"name": name});
    request
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());

    options("identity.command.create", request, Some(key), consent)
}

fn accept(name: &str, key: &str, consent: Consent) -> CallOptions {
    options(
        "identity.key.command.accept",
        json!({"name": name}),
        Some(key),
        consent,
    )
}

fn show(name: &str) -> CallOptions {
    options(
        "identity.query.show",
        json!({"name": name}),
        None,
        Consent::NobodyToAsk,
    )
}

/// `identity show` names the hosting account of the identity's organization (ID-73, SV-9), the
/// one that pays the deposits of its services: `acme`'s for `acme` and for an identity in its
/// space, which has none of its own.
#[scenario]
async fn the_hosting_account_of_the_organization_is_shown() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/ci", "acme", &bob);
    let flow = flow_on(&world);
    let acme = x_ports::chain::identity::hosting_account(1).to_string();
    let globex = x_ports::chain::identity::hosting_account(2).to_string();

    for (name, hosting_account) in [("acme", &acme), ("acme/ci", &acme), ("globex", &globex)] {
        let shown = flow.call(show(name)).await.unwrap();

        assert_eq!(shown["hosting_account"], json!(hosting_account), "{name}");
    }
}

/// The kinds of the effects of an error, in order.
fn effect_kinds(error: &CallError) -> Vec<String> {
    error
        .effects
        .iter()
        .map(|effect| effect["kind"].as_str().unwrap().to_owned())
        .collect()
}

#[scenario]
async fn an_identity_whose_active_key_is_the_acting_key_is_created_in_one_transaction() {
    for fields in [json!({}), json!({"active_key": "bob"})] {
        let world = ExampleWorld::new();
        let flow = flow_on(&world);

        let created = flow
            .call(create_with(
                "beta-team",
                "bob",
                fields.clone(),
                Consent::GivenInAdvance,
            ))
            .await
            .unwrap();

        let bob = substitute_public_key("bob").address().to_string();
        let shown = flow.call(show("beta-team")).await.unwrap();
        assert_eq!(world.node.delivered_fees().len(), 1, "{fields}");
        assert_eq!(created["acceptance"], Value::Null, "{fields}");
        assert_eq!(shown["identity"]["active_key"], json!(bob), "{fields}");
    }
}

#[scenario]
async fn funds_for_the_acting_key_as_the_active_key_are_refused() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let refused = flow
        .call(create_with(
            "beta-team",
            "bob",
            json!({"active_key_funds": "1000"}),
            Consent::GivenInAdvance,
        ))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "active_key_funds_invalid");
    assert!(world.network.calls().is_empty());
}

/// The world with a third key, `dave`, which the signer holds and the chain has no account of.
fn world_with_dave() -> (ExampleWorld, CallFlow) {
    let world = ExampleWorld::new();
    let simple = SimplePorts {
        signer: Rc::new(SubstituteSigner::with_keys(&["alice", "bob", "dave"])),
        ..world.simple_ports()
    };
    let flow = CallFlow::new(simple, world.networks()).mount::<XIdentityRouter>();

    (world, flow)
}

#[scenario]
async fn another_active_key_is_funded_and_accepts_its_offer_in_a_second_transaction() {
    let (world, flow) = world_with_dave();
    let (consent, seen) = person_answering(ConsentAnswer::Given);

    let created = flow
        .call(create_with(
            "beta-team",
            "alice",
            json!({"active_key": "dave", "active_key_funds": "1000000"}),
            consent,
        ))
        .await
        .unwrap();

    let plan = seen.borrow().as_ref().unwrap().plan.clone();
    let dave = substitute_public_key("dave").address();
    let [first, second] = world.node.delivered_fees().try_into().unwrap();
    assert_eq!(json!(first.gas_limit), plan["gas"]);
    assert_eq!(json!(first.amount[0].amount), plan["fee"]["amount"]);
    // The gas the plan assumes the acceptance uses, times the localnet's adjustment of 1.5.
    assert_eq!(second.gas_limit, ACCEPTANCE_GAS_EXPECTED * 3 / 2);
    assert_eq!(json!(second.gas_limit), plan["acceptance"]["gas"]);
    assert_eq!(
        json!(second.amount[0].amount),
        plan["acceptance"]["fee"]["amount"]
    );
    assert_eq!(plan["acceptance"]["label"], json!("dave"));
    // The first transaction sends the fee of the acceptance and the funds, and creates the
    // account; the acceptance pays exactly its planned fee from it, so the funds stay.
    let sent: u128 = 1_000_000 + second.amount[0].amount.parse::<u128>().unwrap();
    assert_eq!(
        plan["sent_to_active_key"],
        json!({"denom": "uakt", "amount": sent.to_string()})
    );
    let account = world.node.account(&dave).unwrap();
    assert_eq!(account.balances, vec![("uakt".to_owned(), 1_000_000)]);
    assert_eq!(account.sequence, 1);
    assert_eq!(created["sent_to_active_key"], plan["sent_to_active_key"]);
    assert_eq!(created["acceptance"]["fee"], plan["acceptance"]["fee"]);
    let shown = flow.call(show("beta-team")).await.unwrap();
    assert_eq!(shown["identity"]["active_key"], json!(dave.to_string()));
    assert_eq!(shown["identity"]["pending_active_key"], Value::Null);
}

/// The flow resolves every key the call names before the operation runs: an active key the
/// signer does not hold is `key_not_found`, and one that signs only for another chain
/// `key_for_another_chain`, before anything is sent.
#[scenario]
async fn an_active_key_nobody_holds_or_for_another_chain_sends_nothing() {
    let world = ExampleWorld::new();
    let simple = SimplePorts {
        signer: Rc::new(
            SubstituteSigner::with_keys(&["alice"])
                .signing_for("bob", SignsFor::Chain("aura-other-1".to_owned())),
        ),
        ..world.simple_ports()
    };
    let flow = CallFlow::new(simple, world.networks()).mount::<XIdentityRouter>();

    let unknown = flow
        .call(create_with(
            "beta-team",
            "alice",
            json!({"active_key": "carol"}),
            Consent::GivenInAdvance,
        ))
        .await
        .unwrap_err();
    let elsewhere = flow
        .call(create_with(
            "beta-team",
            "alice",
            json!({"active_key": "bob"}),
            Consent::GivenInAdvance,
        ))
        .await
        .unwrap_err();
    let acting_elsewhere = flow
        .call(create("beta-team", Some("bob"), Consent::GivenInAdvance))
        .await
        .unwrap_err();

    assert_eq!(unknown.code, "key_not_found");
    assert_eq!(elsewhere.code, "key_for_another_chain");
    assert!(elsewhere.message.contains("aura-other-1"), "{elsewhere:?}");
    assert_eq!(acting_elsewhere.code, "key_for_another_chain");
    assert!(world.network.calls().is_empty());
}

/// A field of the request that names a key and holds no key label is `key_label_invalid`, the
/// code of `--key` too, before the request is read and before anything is sent.
#[scenario]
async fn an_active_key_that_is_no_label_is_key_label_invalid() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    for wrong in [json!("BAD"), json!(7)] {
        let refused = flow
            .call(create_with(
                "beta-team",
                "alice",
                json!({"active_key": wrong}),
                Consent::GivenInAdvance,
            ))
            .await
            .unwrap_err();

        assert_eq!(
            (refused.code.as_str(), refused.error_type.as_str()),
            ("key_label_invalid", "bad_request"),
            "{wrong}"
        );
        assert!(refused.message.contains("`active_key`"), "{refused:?}");
    }
    assert!(world.network.calls().is_empty());
}

/// A delegated key is never an identity's key: as the active key it is `active_key_delegated`,
/// though it acts for the acting key, `alice`, the active key of `acme`, and nothing is
/// simulated or sent.
#[scenario]
async fn a_delegated_key_as_the_active_key_is_active_key_delegated() {
    let world = ExampleWorld::new();
    let signer = SubstituteSigner::with_keys(&["alice", "bob"]).delegating(
        "deploy",
        Delegation {
            identity: "acme".to_owned(),
            messages: vec!["/aura.identity.v1.MsgCreateIdentity".to_owned()],
            hosting_exec_messages: Vec::new(),
        },
    );
    let simple = SimplePorts {
        signer: Rc::new(signer),
        ..world.simple_ports()
    };
    let flow = CallFlow::new(simple, world.networks()).mount::<XIdentityRouter>();

    for operation in ["identity.query.create", "identity.command.create"] {
        let refused = flow
            .call(options(
                operation,
                json!({"name": "beta-team", "active_key": "deploy"}),
                Some("alice"),
                Consent::GivenInAdvance,
            ))
            .await
            .unwrap_err();

        assert_eq!(
            (refused.code.as_str(), refused.error_type.as_str()),
            ("active_key_delegated", "bad_request"),
            "{operation}: {}",
            refused.message
        );
        assert!(refused.message.contains("identity acme"), "{refused:?}");
    }
    assert_eq!(simulations(&world), 0);
    assert_eq!(changing_calls(&world), 0);
}

/// A signer that holds the world's keys and refuses every approval by `bob`, as a person who
/// says no at the signer.
struct BobSaysNo(SubstituteSigner);

#[async_trait(?Send)]
impl SignerRead for BobSaysNo {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        self.0.keys().await
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        self.0.key(label).await
    }
}

#[async_trait(?Send)]
impl Signer for BobSaysNo {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        if approval
            .public_keys()
            .contains(&substitute_public_key("bob"))
        {
            return Err(Failure::new(
                ErrorKind::Forbidden,
                "approval_refused",
                "the person did not approve",
            ));
        }

        self.0.approve(approval).await
    }

    async fn open_bucket_keys(
        &self,
        opening: &x_ports::signer::BucketOpening,
    ) -> Result<x_ports::signer::OpenedAnswer, x_core::Failure> {
        self.0.open_bucket_keys(opening).await
    }
}

#[scenario]
async fn a_second_transaction_the_signer_refuses_leaves_the_identity_and_says_how_to_finish() {
    let world = ExampleWorld::new();
    let simple = SimplePorts {
        signer: Rc::new(BobSaysNo(SubstituteSigner::with_keys(&["alice", "bob"]))),
        ..world.simple_ports()
    };
    let flow = CallFlow::new(simple, world.networks()).mount::<XIdentityRouter>();

    let refused = flow
        .call(create_with(
            "beta-team",
            "alice",
            json!({"active_key": "bob"}),
            Consent::GivenInAdvance,
        ))
        .await
        .unwrap_err();

    assert_eq!(
        (refused.code.as_str(), refused.error_type.as_str()),
        ("active_key_not_accepted", "conflict")
    );
    for text in [
        "approval_refused",
        "`x identity show beta-team` shows it",
        "`x identity key accept beta-team --key bob` finishes it",
    ] {
        assert!(refused.message.contains(text), "{refused:?}");
    }
    assert_eq!(effect_kinds(&refused), ["command_sent", "tx_broadcast"]);
    assert_eq!(world.node.delivered_fees().len(), 1);
    let bob = substitute_public_key("bob").address().to_string();
    let shown = flow.call(show("beta-team")).await.unwrap();
    assert_eq!(shown["identity"]["pending_active_key"], json!(bob));

    // The way the error names finishes it.
    let accepted = flow_on(&world)
        .call(accept("beta-team", "bob", Consent::GivenInAdvance))
        .await
        .unwrap();
    let shown = flow.call(show("beta-team")).await.unwrap();
    assert_eq!(accepted["roles"], json!(["active"]));
    assert_eq!(shown["identity"]["active_key"], json!(bob));
}

/// A signer that holds the world's keys and, when `alice` approves, leaves her `balance`: she
/// spends the rest elsewhere between the plan and the block.
struct AliceSpendsFirst {
    inner: SubstituteSigner,
    node: Rc<SubstituteNode>,
    balance: u128,
}

#[async_trait(?Send)]
impl SignerRead for AliceSpendsFirst {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        self.inner.keys().await
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        self.inner.key(label).await
    }
}

#[async_trait(?Send)]
impl Signer for AliceSpendsFirst {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        let alice = substitute_public_key("alice");
        if approval.public_keys().contains(&alice) {
            let sequence = self.node.account(&alice.address()).unwrap().sequence;
            self.node.set_account(
                &alice.address(),
                NodeAccount::base(7, sequence, vec![("uakt".to_owned(), self.balance)]),
            );
        }

        self.inner.approve(approval).await
    }

    async fn open_bucket_keys(
        &self,
        opening: &x_ports::signer::BucketOpening,
    ) -> Result<x_ports::signer::OpenedAnswer, x_core::Failure> {
        self.inner.open_bucket_keys(opening).await
    }
}

/// A transaction is atomic, as on the chain: when its `MsgSend` fails in the block, the identity
/// its first message created is gone with it, and only the fee left the acting key.
#[scenario]
async fn a_first_transaction_whose_send_fails_in_the_block_creates_no_identity() {
    let world = ExampleWorld::new();
    let request = json!({"name": "beta-team", "active_key": "bob"});
    let plan = flow_on(&world)
        .call(options(
            "identity.query.create",
            request.clone(),
            Some("alice"),
            Consent::NobodyToAsk,
        ))
        .await
        .unwrap();
    let fee: u128 = plan["fee"]["amount"].as_str().unwrap().parse().unwrap();
    // The fee, the name's price and the deposit, and nothing for the transfer.
    let balance = fee + 10_000_000;
    let simple = SimplePorts {
        signer: Rc::new(AliceSpendsFirst {
            inner: SubstituteSigner::with_keys(&["alice", "bob"]),
            node: world.node.clone(),
            balance,
        }),
        ..world.simple_ports()
    };
    let flow = CallFlow::new(simple, world.networks()).mount::<XIdentityRouter>();

    let refused = flow
        .call(options(
            "identity.command.create",
            request,
            Some("alice"),
            Consent::GivenInAdvance,
        ))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "chain_refused");
    let hash = refused.effects[1]["hash"].as_str().unwrap().to_owned();
    for text in [
        "message index: 1",
        "the identity beta-team does not exist",
        &format!("the acting key paid the fee of the refused transaction {hash}, {fee} uakt"),
        "`x identity show beta-team` tells",
    ] {
        assert!(refused.message.contains(text), "{refused:?}");
    }
    assert_eq!(effect_kinds(&refused), ["command_sent", "tx_broadcast"]);
    let shown = flow.call(show("beta-team")).await.unwrap_err();
    assert_eq!(shown.code, "identity_not_found");
    let alice = substitute_public_key("alice").address();
    assert_eq!(
        world.node.account(&alice).unwrap().balances,
        vec![("uakt".to_owned(), 10_000_000)]
    );
    let bob = world
        .node
        .account(&substitute_public_key("bob").address())
        .unwrap();
    assert_eq!(bob.balances, vec![("uakt".to_owned(), 25_000_000)]);
}

/// A first transaction whose block uses more gas than it asked for runs out of gas: the block
/// refuses it with the SDK's `out of gas`, no identity exists, the acting key paid only the
/// fee, and the active key is never asked.
#[scenario]
async fn a_first_transaction_that_runs_out_of_gas_creates_no_identity() {
    let world = ExampleWorld::new();
    // The simulation answers far less gas than the block uses, and more than its ante handler
    // uses: the ante handler passes in the block and takes the fee, and the messages run out.
    world.node.script_simulated_gas(vec![30_000]);
    let signer = Watched::new(|_| {});
    let flow = flow_with(&world, signer.clone(), world.networks());
    let alice = substitute_public_key("alice").address();

    let refused = flow
        .call(create_with_bob_active(Cancellation::new()))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "chain_refused");
    for text in [
        "codespace sdk, code 11: out of gas in location",
        "gasWanted: 45000",
        "the identity beta-team does not exist, and the acting key paid the fee of the refused \
         transaction",
        "1125 uakt",
    ] {
        assert!(refused.message.contains(text), "{refused:?}");
    }
    assert_eq!(signer.asked_of("bob"), 0);
    let shown = flow.call(show("beta-team")).await.unwrap_err();
    assert_eq!(shown.code, "identity_not_found");
    assert_eq!(
        world.node.account(&alice).unwrap().balances,
        vec![("uakt".to_owned(), 1_000_000_000 - 1_125)]
    );
}

/// The node behind a server that takes every broadcast at `check_tx` and answers its block as
/// a chain whose ante handler refused it there answers: a sequence another transaction of the
/// block used first, and no event, so no fee was taken. The node never sees the transaction.
struct AnteRefusesInTheBlock {
    node: Rc<SubstituteNode>,
}

impl SubstituteServer for AnteRefusesInTheBlock {
    fn answer(&self, call: &ReceivedCall) -> ServerAnswer {
        let request: Value = serde_json::from_slice(&call.body).unwrap();
        let result = match request["method"].as_str() {
            Some("broadcast_tx_sync") => {
                json!({"code": 0, "data": "", "log": "", "codespace": "", "hash": ""})
            }
            Some("tx") => json!({"hash": "", "height": "1201", "index": 0, "tx_result": {
                "code": 32, "data": null, "codespace": "sdk", "info": "",
                "log": "account sequence mismatch, expected 1, got 0: incorrect account sequence",
                "gas_wanted": "150000", "gas_used": "0", "events": [],
            }}),
            _ => return self.node.answer(call),
        };
        let body = json!({"jsonrpc": "2.0", "id": 1, "result": result});

        ServerAnswer::Answer(HttpAnswer {
            status: 200,
            body: serde_json::to_vec(&body).unwrap(),
        })
    }
}

/// A first transaction the chain's ante handler refuses in the block wrote nothing: the error
/// says the identity does not exist and that the refused transaction paid no fee, and the
/// acting key's balance and sequence are whole.
#[scenario]
async fn a_first_transaction_the_ante_handler_refuses_in_the_block_pays_no_fee() {
    let world = ExampleWorld::new();
    world.network.place(
        &Network::built_in(LOCALNET).unwrap().rpc,
        Rc::new(AnteRefusesInTheBlock {
            node: world.node.clone(),
        }),
    );
    let flow = flow_on(&world);
    let bob = substitute_public_key("bob").address();

    let refused = flow
        .call(create("beta-team", Some("bob"), Consent::GivenInAdvance))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "chain_refused");
    for text in [
        "whose ante handler refused it, so it changed nothing and paid no fee",
        "the identity beta-team does not exist, and the refused transaction",
        "paid no fee, since the chain's ante handler refused it",
    ] {
        assert!(refused.message.contains(text), "{refused:?}");
    }
    assert!(!refused.message.contains("paid the fee"), "{refused:?}");
    let account = world.node.account(&bob).unwrap();
    assert_eq!(
        (account.sequence, account.balances),
        (0, vec![("uakt".to_owned(), 25_000_000)])
    );
    assert!(world.node.delivered_fees().is_empty());
}

/// The plan's simulation runs the messages in order on a copy of the state: a transfer the
/// creation's cost leaves no funds for fails there, before anything is signed. The balance
/// pays the simulation's fee of 1 uakt, the name's price and the deposit, and nothing more.
#[scenario]
async fn a_transfer_the_creation_leaves_no_funds_for_is_refused_by_the_plan() {
    let world = ExampleWorld::new();
    let alice = substitute_public_key("alice").address();
    world.node.set_account(
        &alice,
        NodeAccount::base(7, 3, vec![("uakt".to_owned(), 10_000_001)]),
    );
    let flow = flow_on(&world);

    let refused = flow
        .call(create_with(
            "beta-team",
            "alice",
            json!({"active_key": "bob"}),
            Consent::GivenInAdvance,
        ))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "chain_refused");
    assert!(
        refused.message.contains("message index: 1")
            && refused.message.contains("insufficient funds"),
        "{refused:?}"
    );
    assert_eq!(changing_calls(&world), 0);
    assert_eq!(
        world.node.account(&alice).unwrap().balances,
        vec![("uakt".to_owned(), 10_000_001)]
    );
}

/// A signer that holds the world's keys, records which key each approval asks for, and lets a
/// test act when a key is asked: the person presses Ctrl-C, or the node hides the block.
struct Watched {
    inner: SubstituteSigner,
    asked: RefCell<Vec<PublicKey>>,
    when_asked: Box<dyn Fn(&PublicKey)>,
}

impl Watched {
    fn new(when_asked: impl Fn(&PublicKey) + 'static) -> Rc<Self> {
        Rc::new(Self {
            inner: SubstituteSigner::with_keys(&["alice", "bob"]),
            asked: RefCell::new(Vec::new()),
            when_asked: Box::new(when_asked),
        })
    }

    /// How many approvals asked for the test key `label`.
    fn asked_of(&self, label: &str) -> usize {
        let key = substitute_public_key(label);

        self.asked
            .borrow()
            .iter()
            .filter(|asked| **asked == key)
            .count()
    }
}

#[async_trait(?Send)]
impl SignerRead for Watched {
    async fn keys(&self) -> Result<Vec<KeyInfo>, Failure> {
        self.inner.keys().await
    }

    async fn key(&self, label: &KeyLabel) -> Result<KeyInfo, Failure> {
        self.inner.key(label).await
    }
}

#[async_trait(?Send)]
impl Signer for Watched {
    async fn approve(&self, approval: Approval) -> Result<Approved, Failure> {
        for public_key in approval.public_keys() {
            self.asked.borrow_mut().push(public_key);
            (self.when_asked)(&public_key);
        }

        self.inner.approve(approval).await
    }

    async fn open_bucket_keys(
        &self,
        opening: &x_ports::signer::BucketOpening,
    ) -> Result<x_ports::signer::OpenedAnswer, x_core::Failure> {
        self.inner.open_bucket_keys(opening).await
    }
}

/// The flow of the world on `signer`, with `networks`.
fn flow_with(world: &ExampleWorld, signer: Rc<Watched>, networks: Vec<Network>) -> CallFlow {
    let simple = SimplePorts {
        signer,
        ..world.simple_ports()
    };

    CallFlow::new(simple, networks).mount::<XIdentityRouter>()
}

/// `identity create beta-team --active-key bob` acting as `alice`, with consent in advance and
/// `cancellation`.
fn create_with_bob_active(cancellation: Cancellation) -> CallOptions {
    CallOptions {
        cancellation,
        ..create_with(
            "beta-team",
            "alice",
            json!({"active_key": "bob"}),
            Consent::GivenInAdvance,
        )
    }
}

/// The message of an error after the first transaction says how to see and finish the identity.
fn says_how_to_finish(error: &CallError) {
    for text in [
        "`x identity show beta-team` tells",
        "while it shows the offer of the active key to `bob`, `x identity key accept beta-team --key bob` finishes it",
    ] {
        assert!(error.message.contains(text), "{error:?}");
    }
}

/// The acceptance's simulation uses more gas than the plan assumed: the active key is never asked
/// to sign, and the error says what the key holds and that it needs the fee of a new acceptance.
#[scenario]
async fn an_acceptance_that_uses_more_gas_than_the_plan_assumed_is_not_signed() {
    let world = ExampleWorld::new();
    world
        .node
        .script_simulated_gas(vec![100_000, ACCEPTANCE_GAS_EXPECTED + 1]);
    let signer = Watched::new(|_| {});
    let flow = flow_with(&world, signer.clone(), world.networks());

    let refused = flow
        .call(create_with_bob_active(Cancellation::new()))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "acceptance_gas_over_expected");
    for text in [
        "used 100001 gas, more than the 100000 the plan assumed",
        "The key received 3750 uakt in the first transaction",
        "which the key must hold",
        "`x identity show beta-team` shows the identity",
        "`x identity key accept beta-team --key bob`",
    ] {
        assert!(refused.message.contains(text), "{refused:?}");
    }
    assert_eq!(signer.asked_of("bob"), 0);
    assert_eq!(signer.asked_of("alice"), 1);
    assert_eq!(effect_kinds(&refused), ["command_sent", "tx_broadcast"]);
    assert_eq!(world.node.delivered_fees().len(), 1);
}

/// After a Ctrl-C after the first transaction's block the identity exists and still offers its
/// active key to `bob`: the second transaction never left, and the error carries the first
/// broadcast alone.
async fn the_offer_is_pending_and_only_the_first_was_broadcast(
    world: &ExampleWorld,
    refused: &CallError,
) {
    assert_eq!(
        (refused.code.as_str(), refused.error_type.as_str()),
        ("cancelled", "cancelled")
    );
    assert!(
        refused.message.contains("the identity beta-team exists"),
        "{refused:?}"
    );
    says_how_to_finish(refused);
    assert_eq!(effect_kinds(refused), ["command_sent", "tx_broadcast"]);
    assert_eq!(changing_calls(world), 1);
    assert_eq!(world.node.delivered_fees().len(), 1);
    let bob = substitute_public_key("bob").address().to_string();
    let shown = flow_on(world).call(show("beta-team")).await.unwrap();
    assert_eq!(shown["identity"]["pending_active_key"], json!(bob));
    assert_eq!(shown["identity"]["active_key"], Value::Null);
}

/// Ctrl-C while the active key is asked to sign is `cancelled`: the chain port drops the
/// signature and never broadcasts the acceptance, and the error says the identity exists.
#[scenario]
async fn ctrl_c_during_the_acceptance_s_approval_broadcasts_nothing_more() {
    let world = ExampleWorld::new();
    let cancellation = Cancellation::new();
    let pressed = cancellation.clone();
    let bob = substitute_public_key("bob");
    let signer = Watched::new(move |key| {
        if *key == bob {
            pressed.cancel();
        }
    });
    let flow = flow_with(&world, signer.clone(), world.networks());

    let refused = flow
        .call(create_with_bob_active(cancellation))
        .await
        .unwrap_err();

    assert_eq!(signer.asked_of("bob"), 1);
    the_offer_is_pending_and_only_the_first_was_broadcast(&world, &refused).await;
}

/// Ctrl-C while the acting key is asked to sign the first transaction is `cancelled`: nothing
/// is broadcast, no identity exists, and the active key is never asked.
#[scenario]
async fn ctrl_c_during_the_first_approval_sends_nothing_and_creates_no_identity() {
    let world = ExampleWorld::new();
    let cancellation = Cancellation::new();
    let pressed = cancellation.clone();
    let alice = substitute_public_key("alice");
    let signer = Watched::new(move |key| {
        if *key == alice {
            pressed.cancel();
        }
    });
    let flow = flow_with(&world, signer.clone(), world.networks());

    let refused = flow
        .call(create_with_bob_active(cancellation))
        .await
        .unwrap_err();

    assert_eq!(
        (refused.code.as_str(), refused.error_type.as_str()),
        ("cancelled", "cancelled")
    );
    assert!(refused.effects.is_empty(), "{refused:?}");
    assert_eq!(changing_calls(&world), 0);
    assert_eq!(signer.asked_of("bob"), 0);
    let shown = flow_on(&world).call(show("beta-team")).await.unwrap_err();
    assert_eq!(shown.code, "identity_not_found");
}

/// The node behind a server that presses Ctrl-C right after it answered a call `when` picks,
/// given the call's JSON-RPC request and the node's answer.
struct PressesCtrlC<When> {
    node: Rc<SubstituteNode>,
    cancellation: Cancellation,
    when: When,
}

impl<When: Fn(&Value, &Value) -> bool> SubstituteServer for PressesCtrlC<When> {
    fn answer(&self, call: &ReceivedCall) -> ServerAnswer {
        let answer = self.node.answer(call);
        let request: Value = serde_json::from_slice(&call.body).unwrap();
        if let ServerAnswer::Answer(http) = &answer {
            let body: Value = serde_json::from_slice(&http.body).unwrap();
            if (self.when)(&request, &body) {
                self.cancellation.cancel();
            }
        }

        answer
    }
}

/// The world's node behind [`PressesCtrlC`], on `cancellation`.
fn ctrl_c_at(
    world: &ExampleWorld,
    cancellation: &Cancellation,
    when: impl Fn(&Value, &Value) -> bool + 'static,
) {
    let localnet = Network::built_in(LOCALNET).unwrap();
    world.network.place(
        &localnet.rpc,
        Rc::new(PressesCtrlC {
            node: world.node.clone(),
            cancellation: cancellation.clone(),
            when,
        }),
    );
}

/// Ctrl-C as the first transaction's block is seen, before the acceptance is simulated, is
/// `cancelled`: the acceptance is neither simulated nor signed.
#[scenario]
async fn ctrl_c_after_the_first_block_and_before_the_acceptance_s_simulation() {
    let world = ExampleWorld::new();
    let cancellation = Cancellation::new();
    ctrl_c_at(&world, &cancellation, |request, answer| {
        request["method"] == "tx" && answer.get("result").is_some()
    });
    let signer = Watched::new(|_| {});
    let flow = flow_with(&world, signer.clone(), world.networks());

    let refused = flow
        .call(create_with_bob_active(cancellation))
        .await
        .unwrap_err();

    // The command's own plan simulated the first transaction; nothing simulated the second.
    assert_eq!(simulations(&world), 1);
    assert_eq!(signer.asked_of("bob"), 0);
    the_offer_is_pending_and_only_the_first_was_broadcast(&world, &refused).await;
}

/// The hex of `text`'s bytes, as a query's protobuf carries an address.
fn hex_of(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02x}")).collect()
}

/// Ctrl-C while the acceptance is being simulated, as the active key's account is read, is
/// `cancelled` and not `active_key_not_accepted`: the simulation is not sent and the key never
/// asked.
#[scenario]
async fn ctrl_c_during_the_acceptance_s_simulation_is_cancelled() {
    let world = ExampleWorld::new();
    let cancellation = Cancellation::new();
    let bob = hex_of(substitute_public_key("bob").address().as_str());
    ctrl_c_at(&world, &cancellation, move |request, _| {
        request["params"]["path"] == "/cosmos.auth.v1beta1.Query/Account"
            && request["params"]["data"]
                .as_str()
                .is_some_and(|data| data.contains(&bob))
    });
    let signer = Watched::new(|_| {});
    let flow = flow_with(&world, signer.clone(), world.networks());

    let refused = flow
        .call(create_with_bob_active(cancellation))
        .await
        .unwrap_err();

    assert_eq!(simulations(&world), 1);
    assert_eq!(signer.asked_of("bob"), 0);
    the_offer_is_pending_and_only_the_first_was_broadcast(&world, &refused).await;
}

/// A block that refuses the acceptance took its fee from the active key: the error is
/// `active_key_not_accepted` and says the key may hold too little now for `x identity key
/// accept`, whose transaction pays its own fee.
#[scenario]
async fn an_acceptance_the_block_refuses_says_its_fee_was_taken() {
    let world = ExampleWorld::new();
    let aura = world.aura.clone();
    let bob = substitute_public_key("bob");
    // Between the check and the block, bob becomes the active key of another identity.
    let signer = Watched::new(move |key| {
        if *key == bob {
            let control = substitute_public_key("initech-control").address();
            aura.add_identity("initech", &control, &bob.address());
        }
    });
    let flow = flow_with(&world, signer, world.networks());

    let refused = flow
        .call(create_with_bob_active(Cancellation::new()))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "active_key_not_accepted");
    for text in [
        "key in use",
        "which changed nothing but paid its fee",
        "that fee, 3750 uakt, came from `bob`",
        "the key may hold too little now for `x identity key accept`",
        "`x identity show beta-team` shows it",
        "`x identity key accept beta-team --key bob` finishes it",
    ] {
        assert!(refused.message.contains(text), "{refused:?}");
    }
    assert_eq!(
        effect_kinds(&refused),
        [
            "command_sent",
            "tx_broadcast",
            "command_sent",
            "tx_broadcast"
        ]
    );
    assert_eq!(world.node.delivered_fees().len(), 2);
}

/// An acceptance broadcast but not seen in a block keeps its own code: x does not know it did not
/// land, so it says the acceptance may still be in a block.
#[scenario]
async fn an_acceptance_no_block_shows_keeps_its_code_and_says_it_may_be_in_one() {
    let world = ExampleWorld::new();
    let node = world.node.clone();
    let bob = substitute_public_key("bob");
    let signer = Watched::new(move |key| {
        if *key == bob {
            node.set_looks_before_inclusion(u32::MAX);
        }
    });
    let flow = flow_with(&world, signer, world.networks());

    let refused = flow
        .call(create_with_bob_active(Cancellation::new()))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "tx_not_included");
    assert!(
        refused
            .message
            .contains("the identity beta-team exists, and its active key's acceptance"),
        "{refused:?}"
    );
    assert!(
        refused.message.contains("may still be in a block"),
        "{refused:?}"
    );
    says_how_to_finish(&refused);
    assert_eq!(
        effect_kinds(&refused),
        [
            "command_sent",
            "tx_broadcast",
            "command_sent",
            "tx_broadcast"
        ]
    );
}

/// A first transaction broadcast but not seen in a block keeps its own code and says the
/// identity may exist once it is in one; the active key is never asked to sign.
#[scenario]
async fn a_first_transaction_no_block_shows_says_the_identity_may_exist() {
    let world = ExampleWorld::new();
    world.node.set_looks_before_inclusion(u32::MAX);
    let signer = Watched::new(|_| {});
    let flow = flow_with(&world, signer.clone(), world.networks());

    let refused = flow
        .call(create_with_bob_active(Cancellation::new()))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "tx_not_included");
    assert!(
        refused
            .message
            .contains("the identity beta-team may exist once the transaction"),
        "{refused:?}"
    );
    says_how_to_finish(&refused);
    assert_eq!(signer.asked_of("bob"), 0);
}

/// The acceptance's gas follows the network's adjustment as any transaction's: with an
/// adjustment of 4 it asks for 400000 gas, and the simulation within the plan's assumption
/// passes the check after the first block.
#[scenario]
async fn a_large_gas_adjustment_raises_the_acceptance_s_gas_and_it_is_signed() {
    let world = ExampleWorld::new();
    let mut localnet = Network::built_in(LOCALNET).unwrap();
    localnet.gas_adjustment = "4".to_owned();
    let signer = Watched::new(|_| {});
    let flow = flow_with(&world, signer.clone(), vec![localnet]);

    let created = flow
        .call(create_with_bob_active(Cancellation::new()))
        .await
        .unwrap();

    let [_, second] = world.node.delivered_fees().try_into().unwrap();
    assert_eq!(second.gas_limit, 400_000);
    assert_eq!(created["acceptance"]["gas_wanted"], json!(400_000));
    assert_eq!(signer.asked_of("bob"), 1);
}

/// An active key that is already the active key of another identity is refused before anything
/// is signed.
#[scenario]
async fn an_active_key_of_another_identity_is_refused_before_anything_is_signed() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    world.aura.add_identity("initech", &bob, &bob);
    let signer = Watched::new(|_| {});
    let flow = flow_with(&world, signer.clone(), world.networks());

    let refused = flow
        .call(create_with_bob_active(Cancellation::new()))
        .await
        .unwrap_err();

    assert_eq!(
        (refused.code.as_str(), refused.error_type.as_str()),
        ("active_key_in_use", "conflict")
    );
    assert!(signer.asked.borrow().is_empty());
    assert_eq!(changing_calls(&world), 0);
}

/// The plan of the two transactions the person saw differs from the command's own: nothing is
/// signed, by either key.
#[scenario]
async fn a_plan_of_two_transactions_that_changed_signs_nothing() {
    let world = ExampleWorld::new();
    world.node.script_simulated_gas(vec![100_000, 10_000_000]);
    let signer = Watched::new(|_| {});
    let flow = flow_with(&world, signer.clone(), world.networks());
    let (consent, seen) = person_answering(ConsentAnswer::Given);

    let refused = flow
        .call(create_with(
            "beta-team",
            "alice",
            json!({"active_key": "bob"}),
            consent,
        ))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "plan_changed");
    assert_eq!(
        seen.borrow().as_ref().unwrap().plan["acceptance"]["label"],
        json!("bob")
    );
    assert!(signer.asked.borrow().is_empty());
    assert_eq!(changing_calls(&world), 0);
}

#[scenario]
async fn a_key_accepts_the_control_key_an_identity_offers_it() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let accepted = flow
        .call(accept("globex", "alice", Consent::GivenInAdvance))
        .await
        .unwrap();

    let alice = substitute_public_key("alice").address().to_string();
    let shown = flow.call(show("globex")).await.unwrap();
    assert_eq!(accepted["roles"], json!(["control"]));
    assert_eq!(shown["identity"]["control_key"], json!(alice));
    assert_eq!(shown["identity"]["pending_control_key"], Value::Null);
}

#[scenario]
async fn a_key_offered_both_roles_accepts_both_in_one_transaction_the_active_first() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    let control = substitute_public_key("delta-control").address();
    world.aura.add_identity("delta-team", &control, &control);
    world.aura.offer_active_key("delta-team", &bob);
    world
        .aura
        .offer_control_key("delta-team", &bob, TransferMode::Rotate, None, None);
    let flow = flow_on(&world);

    let accepted = flow
        .call(accept("delta-team", "bob", Consent::GivenInAdvance))
        .await
        .unwrap();

    let shown = flow.call(show("delta-team")).await.unwrap();
    assert_eq!(accepted["roles"], json!(["active", "control"]));
    assert_eq!(world.node.delivered_fees().len(), 1);
    assert_eq!(shown["identity"]["active_key"], json!(bob.to_string()));
    assert_eq!(shown["identity"]["control_key"], json!(bob.to_string()));
}

#[scenario]
async fn a_key_no_identity_offers_a_role_accepts_nothing() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);

    let refused = flow
        .call(accept("acme", "bob", Consent::GivenInAdvance))
        .await
        .unwrap_err();
    let missing = flow
        .call(accept("nobody", "bob", Consent::GivenInAdvance))
        .await
        .unwrap_err();

    assert_eq!(
        (refused.code.as_str(), refused.error_type.as_str()),
        ("key_offer_not_found", "not_found")
    );
    assert_eq!(missing.code, "identity_not_found");
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

/// An offer whose issuer no longer controls the identity no longer counts (ID-51): the plan's
/// simulation finds it, and the chain's refusal is the router's `key_offer_not_found`.
#[scenario]
async fn an_offer_of_a_former_controller_is_key_offer_not_found() {
    let world = ExampleWorld::new();
    let control = substitute_public_key("delta-control").address();
    world.aura.add_identity("delta-team", &control, &control);
    world
        .aura
        .offer_active_key("delta-team", &substitute_public_key("bob").address());
    world.aura.offer_control_key(
        "delta-team",
        &substitute_public_key("alice").address(),
        TransferMode::Rotate,
        None,
        None,
    );
    let flow = flow_on(&world);
    flow.call(accept("delta-team", "alice", Consent::GivenInAdvance))
        .await
        .unwrap();

    let refused = flow
        .call(accept("delta-team", "bob", Consent::GivenInAdvance))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "key_offer_not_found");
    assert!(
        refused.message.contains("no longer controls the identity"),
        "{refused:?}"
    );
    assert_eq!(world.node.delivered_fees().len(), 1);
}

/// A stale offer of one role no longer blocks a valid offer of the other: the plan skips the
/// active offer a former controller made, says why, and the key takes the control key.
#[scenario]
async fn a_stale_offer_is_skipped_and_the_valid_one_accepted() {
    let world = ExampleWorld::new();
    let control = substitute_public_key("delta-control").address();
    let alice = substitute_public_key("alice").address();
    let bob = substitute_public_key("bob").address();
    world.aura.add_identity("delta-team", &control, &control);
    world.aura.offer_active_key("delta-team", &bob);
    world
        .aura
        .offer_control_key("delta-team", &alice, TransferMode::Rotate, None, None);
    let flow = flow_on(&world);
    flow.call(accept("delta-team", "alice", Consent::GivenInAdvance))
        .await
        .unwrap();
    // alice controls delta-team now, and offers bob its control key; bob's active offer is
    // delta-control's, a former controller's.
    world
        .aura
        .offer_control_key("delta-team", &bob, TransferMode::Rotate, None, None);

    let plan = flow
        .call(options(
            "identity.key.query.accept",
            json!({"name": "delta-team"}),
            Some("bob"),
            Consent::NobodyToAsk,
        ))
        .await
        .unwrap();
    let accepted = flow
        .call(accept("delta-team", "bob", Consent::GivenInAdvance))
        .await
        .unwrap();

    assert_eq!(plan["roles"], json!(["control"]));
    assert_eq!(plan["skipped"][0]["role"], json!("active"));
    assert!(
        plan["skipped"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("no longer controls the identity"),
        "{plan}"
    );
    assert_eq!(accepted["roles"], json!(["control"]));
    let shown = flow.call(show("delta-team")).await.unwrap();
    assert_eq!(shown["identity"]["control_key"], json!(bob.to_string()));
    assert_eq!(
        shown["identity"]["pending_active_key"],
        json!(bob.to_string())
    );
}

/// A control offer in the mode `WHOLE` or `IDENTITY` is accepted by `x identity transfer accept`
/// (X-46), not by `identity key accept`: the plan skips it with that reason while the active
/// offer is accepted, and nothing of the transfer is signed.
#[scenario]
async fn a_whole_offer_is_skipped_while_the_active_offer_is_accepted() {
    let world = ExampleWorld::new();
    let control = substitute_public_key("delta-control").address();
    let bob = substitute_public_key("bob").address();
    world.aura.add_identity("delta-team", &control, &control);
    world.aura.offer_active_key("delta-team", &bob);
    world
        .aura
        .offer_control_key("delta-team", &bob, TransferMode::Whole, None, None);
    let flow = flow_on(&world);

    let plan = flow
        .call(options(
            "identity.key.query.accept",
            json!({"name": "delta-team"}),
            Some("bob"),
            Consent::NobodyToAsk,
        ))
        .await
        .unwrap();
    let accepted = flow
        .call(accept("delta-team", "bob", Consent::GivenInAdvance))
        .await
        .unwrap();

    assert_eq!(plan["roles"], json!(["active"]));
    assert_eq!(plan["skipped"][0]["role"], json!("control"));
    let reason = plan["skipped"][0]["reason"].as_str().unwrap();
    assert!(reason.contains("WHOLE"), "{reason}");
    assert!(
        reason.contains("`x identity transfer accept delta-team`"),
        "{reason}"
    );
    assert_eq!(accepted["roles"], json!(["active"]));
    let shown = flow.call(show("delta-team")).await.unwrap();
    assert_eq!(shown["identity"]["active_key"], json!(bob.to_string()));
    assert_eq!(shown["identity"]["control_key"], json!(control.to_string()));
    assert_eq!(
        shown["identity"]["pending_control_key"],
        json!(bob.to_string()),
        "the transfer offer stays pending"
    );
}

/// With only a `WHOLE` offer pending the command is `key_offer_not_found`, whose message does not
/// say the identity offers no role: it says a transfer offer is pending and names the command.
#[scenario]
async fn a_whole_offer_alone_is_key_offer_not_found_with_the_reason() {
    let world = ExampleWorld::new();
    let control = substitute_public_key("delta-control").address();
    let bob = substitute_public_key("bob").address();
    world.aura.add_identity("delta-team", &control, &control);
    world
        .aura
        .offer_control_key("delta-team", &bob, TransferMode::Whole, None, None);
    let flow = flow_on(&world);

    let refused = flow
        .call(accept("delta-team", "bob", Consent::GivenInAdvance))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "key_offer_not_found");
    assert!(
        refused
            .message
            .contains("a transfer offer in the mode TRANSFER_MODE_WHOLE is pending")
            && refused
                .message
                .contains("`x identity transfer accept delta-team`"),
        "{refused:?}"
    );
    assert!(!refused.message.contains("offers"), "{refused:?}");
    assert_eq!(changing_calls(&world), 0);
}

/// An active offer to a key that is the active key of another identity is one the chain would
/// refuse (`key in use`): the plan skips it with its reason, so a valid control offer is still
/// accepted, and without another offer the command is `key_offer_not_found` with the reason.
#[scenario]
async fn an_active_offer_to_a_key_active_elsewhere_is_skipped() {
    let world = ExampleWorld::new();
    let control = substitute_public_key("delta-control").address();
    let bob = substitute_public_key("bob").address();
    world.aura.add_identity(
        "initech",
        &substitute_public_key("initech-control").address(),
        &bob,
    );
    world.aura.add_identity("delta-team", &control, &control);
    world.aura.offer_active_key("delta-team", &bob);
    world.aura.add_identity("gamma-team", &control, &control);
    world.aura.offer_active_key("gamma-team", &bob);
    world
        .aura
        .offer_control_key("gamma-team", &bob, TransferMode::Rotate, None, None);
    let flow = flow_on(&world);

    let refused = flow
        .call(accept("delta-team", "bob", Consent::GivenInAdvance))
        .await
        .unwrap_err();
    let plan = flow
        .call(options(
            "identity.key.query.accept",
            json!({"name": "gamma-team"}),
            Some("bob"),
            Consent::NobodyToAsk,
        ))
        .await
        .unwrap();
    let accepted = flow
        .call(accept("gamma-team", "bob", Consent::GivenInAdvance))
        .await
        .unwrap();

    let in_use = "is the active key of the identity initech already";
    assert_eq!(refused.code, "key_offer_not_found");
    assert!(
        refused
            .message
            .contains(&format!("the active offer: {bob} {in_use}")),
        "{refused:?}"
    );
    assert_eq!(plan["roles"], json!(["control"]));
    assert_eq!(plan["skipped"][0]["role"], json!("active"));
    assert!(
        plan["skipped"][0]["reason"]
            .as_str()
            .unwrap()
            .contains(in_use),
        "{plan}"
    );
    assert_eq!(accepted["roles"], json!(["control"]));
    let shown = flow.call(show("gamma-team")).await.unwrap();
    assert_eq!(shown["identity"]["control_key"], json!(bob.to_string()));
    assert_eq!(world.node.delivered_fees().len(), 1);
}

/// The type of the messages of the delegated keys of the replacements.
const CREATE_SERVICE: &str = "/aura.service.v1.MsgCreateService";

/// `identity key replace` of `name`'s key of `role` to `new_key` with 1000000 uakt, acting with
/// `key`, with `fields` besides.
fn replace(name: &str, role: &str, key: &str, new_key: &str, fields: Value) -> CallOptions {
    let mut request = json!({
        "name": name, "role": role, "new_key": new_key, "new_key_funds": "1000000",
    });
    request
        .as_object_mut()
        .unwrap()
        .extend(fields.as_object().unwrap().clone());

    options(
        "identity.key.command.replace",
        request,
        Some(key),
        Consent::GivenInAdvance,
    )
}

/// The delegated key of `acme` whose types are exactly the tranche-key's (aura-spec MS-92).
const GATEWAY: &str = "gateway";
const DRAW_BUDGET: &str = "/aura.budget.v1.MsgDrawBudget";
const SETTLE_TRANCHE: &str = "/aura.budget.v1.MsgSettleTranche";

/// The delegated key of `acme` whose scope holds `MsgHostingExec`, with the inner types `HOSTED`.
const HOSTING: &str = "hosting";
const HOSTING_EXEC: &str = "/aura.identity.v1.MsgHostingExec";
const HOSTED: [&str; 2] = [
    "/aura.deployment.v1beta4.MsgCloseDeployment",
    "/aura.market.v1beta5.MsgCreateLease",
];

/// A signer of `alice`, `bob`, `carol`, `dave`, the delegated key `release` of `acme`, which may
/// create services, and the delegated key `deploy` of `beta-team`, which may create services and
/// send coins.
fn four_keys() -> SubstituteSigner {
    SubstituteSigner::with_keys(&["alice", "bob", "carol", "dave"])
        .delegating(
            ExampleWorld::DELEGATED_KEY,
            Delegation {
                identity: "acme".to_owned(),
                messages: vec![CREATE_SERVICE.to_owned()],
                hosting_exec_messages: Vec::new(),
            },
        )
        .delegating(
            GATEWAY,
            Delegation {
                identity: "acme".to_owned(),
                messages: vec![DRAW_BUDGET.to_owned(), SETTLE_TRANCHE.to_owned()],
                hosting_exec_messages: Vec::new(),
            },
        )
        .delegating(
            HOSTING,
            Delegation {
                identity: "acme".to_owned(),
                messages: vec![HOSTING_EXEC.to_owned()],
                hosting_exec_messages: HOSTED.iter().map(|inner| (*inner).to_owned()).collect(),
            },
        )
        .delegating(
            "deploy",
            Delegation {
                identity: "beta-team".to_owned(),
                messages: vec![
                    CREATE_SERVICE.to_owned(),
                    "/cosmos.bank.v1beta1.MsgSend".to_owned(),
                ],
                hosting_exec_messages: Vec::new(),
            },
        )
}

/// The world's ports with the signer of [`four_keys`].
fn simple_of(world: &ExampleWorld) -> SimplePorts {
    SimplePorts {
        signer: Rc::new(four_keys()),
        ..world.simple_ports()
    }
}

/// The world and a flow on [`simple_of`] it.
fn world_of_four() -> (ExampleWorld, CallFlow) {
    let world = ExampleWorld::new();
    let flow = CallFlow::new(simple_of(&world), world.networks()).mount::<XIdentityRouter>();

    (world, flow)
}

/// The port set of the world with the signer of [`four_keys`], and the context of a call that
/// names `keys`.
fn port_set_of(world: &ExampleWorld) -> x_ports::port_set::PortSet {
    x_ports::port_set::PortSet::new(simple_of(world))
}

fn binding(keys: Vec<x_core::NamedKey>) -> x_ports::port_set::CallBinding {
    x_ports::port_set::CallBinding {
        network: Network::built_in(LOCALNET),
        context: Rc::new(x_core::CallContext::new(x_core::CallContextOptions {
            acting_key: None,
            named_keys: keys,
            cancellation: Cancellation::new(),
        })),
    }
}

/// The delegated key `label` of `identity` creates the service `<identity>:<name>` through the
/// chain port, as the router `service` does: the flow's reading of the active key it acts for,
/// then one `MsgExec` whose fee the allowance of that key pays. The address it acted for.
async fn delegated_creates(
    world: &ExampleWorld,
    label: &str,
    identity: &str,
    name: &str,
) -> Result<String, Failure> {
    use x_ports::chain::TxMessage;

    let port_set = port_set_of(world);
    let label = KeyLabel::parse(label).unwrap();
    let (reading, _reading_life) = port_set.for_call(binding(Vec::new()));
    let delegated = reading
        .chain
        .reading()
        .delegated(
            &label,
            Delegation {
                identity: identity.to_owned(),
                messages: vec![CREATE_SERVICE.to_owned()],
                hosting_exec_messages: Vec::new(),
            },
        )
        .await?;
    let acts_for = delegated.acts_for.to_string();
    let key = x_core::NamedKey {
        public_key: substitute_public_key(label.as_str()),
        label: label.clone(),
        delegated: Some(delegated),
    };
    let (ports, _life) = port_set.for_call(binding(vec![key]));
    let messages = vec![TxMessage::of(
        &aura_chain_sdk::aura::service::v1::MsgCreateService {
            signer: acts_for.clone(),
            name: name.to_owned(),
            kind: "xmcp".to_owned(),
            capabilities_hash: vec![7; 32].into(),
            sealed: false,
        },
    )];
    let labels = [label];
    let estimate = ports.chain.reading().estimate(&labels, &messages).await?;
    ports.chain.submit(&labels, messages, &estimate).await?;

    Ok(acts_for)
}

/// The grants `granter` gives on the chain, by grantee and type.
async fn grants_of(world: &ExampleWorld, granter: &str) -> Vec<(String, String)> {
    let (ports, _life) = port_set_of(world).for_call(binding(Vec::new()));

    ports
        .chain
        .reading()
        .grants_of_granter(&substitute_public_key(granter).address())
        .await
        .unwrap()
        .into_iter()
        .map(|grant| (grant.grantee.to_string(), grant.described()))
        .collect()
}

/// The allowances `granter` gives on the chain: grantee and spend limit; none has a term.
async fn allowances_of(world: &ExampleWorld, granter: &str) -> Vec<(String, String)> {
    let (ports, _life) = port_set_of(world).for_call(binding(Vec::new()));

    ports
        .chain
        .reading()
        .allowances_of_granter(&substitute_public_key(granter).address())
        .await
        .unwrap()
        .into_iter()
        .map(|allowance| {
            assert_eq!(allowance.expiration, None, "a moved allowance has no term");
            (
                allowance.grantee.to_string(),
                x_ports::chain::grants::coins_text(&allowance.spend_limit),
            )
        })
        .collect()
}

/// The active key of `acme`, its control key too, is replaced by `bob` in two transactions: the
/// first funds `bob`, the second, of `alice` and `bob`, offers and accepts the role and, with
/// `--replaced-key alice`, moves the delegation of `release`, a delegated key of `acme` on the
/// signer's list, to `bob`: its grant of a type of its scope, and its allowance with what is left
/// of its limit and no term. `alice`'s grant to `dave`, no delegated key, and its grant to
/// `release` of a type outside the scope stay with `alice`, and the plan lists them. The
/// delegated key then acts for `bob`, read from the chain, and `bob`'s allowance pays its fee.
#[scenario]
async fn an_active_key_s_replacement_moves_its_grants_and_the_delegated_key_acts_for_the_new_key() {
    let (world, flow) = world_of_four();
    let alice = substitute_public_key("alice").address();
    let release = substitute_public_key(ExampleWorld::DELEGATED_KEY).address();
    let dave = substitute_public_key("dave").address();
    world.node.set_grant(&alice, &dave, CREATE_SERVICE, None);
    world
        .node
        .set_grant(&alice, &release, "/cosmos.bank.v1beta1.MsgSend", None);
    let before = delegated_creates(&world, ExampleWorld::DELEGATED_KEY, "acme", "before")
        .await
        .unwrap();
    assert_eq!(before, alice.to_string());
    let fee_paid: u128 = world.node.delivered_fees()[0].amount[0]
        .amount
        .parse()
        .unwrap();
    let left = format!("{}uakt", ExampleWorld::DELEGATED_SPEND_LIMIT - fee_paid);

    let plan = flow
        .call(options(
            "identity.key.query.replace",
            json!({"name": "acme", "role": "active", "new_key": "bob",
                   "new_key_funds": "1000000", "replaced_key": "alice"}),
            Some("alice"),
            Consent::NobodyToAsk,
        ))
        .await
        .unwrap();
    let stays: Vec<&str> = plan["plan"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|step| step.as_str())
        .filter(|step| step.starts_with("leave the grant of"))
        .collect();
    assert!(
        stays.iter().any(|step| step.contains(&dave.to_string())),
        "{stays:?}"
    );
    assert!(
        stays
            .iter()
            .any(|step| step.contains("MsgSend") && step.contains(&release.to_string())),
        "{stays:?}"
    );
    let replaced = flow
        .call(replace(
            "acme",
            "active",
            "alice",
            "bob",
            json!({"replaced_key": "alice"}),
        ))
        .await
        .unwrap();

    assert_eq!(replaced["role"], json!("active"));
    let shown = flow.call(show("acme")).await.unwrap();
    let bob = substitute_public_key("bob").address().to_string();
    assert_eq!(shown["identity"]["active_key"], json!(bob));
    assert_eq!(shown["identity"]["control_key"], json!(alice.to_string()));
    assert_eq!(
        grants_of(&world, "alice").await,
        [
            (dave.to_string(), CREATE_SERVICE.to_owned()),
            (
                release.to_string(),
                "/cosmos.bank.v1beta1.MsgSend".to_owned()
            ),
        ]
    );
    assert_eq!(
        grants_of(&world, "bob").await,
        [(release.to_string(), CREATE_SERVICE.to_owned())]
    );
    assert_eq!(allowances_of(&world, "alice").await, []);
    assert_eq!(
        allowances_of(&world, "bob").await,
        [(release.to_string(), left)]
    );

    let after = delegated_creates(&world, ExampleWorld::DELEGATED_KEY, "acme", "after")
        .await
        .unwrap();
    assert_eq!(after, bob);
    let fee = world.node.delivered_fees().pop().unwrap();
    assert_eq!(fee.granter, bob);
}

/// The node of a world knows the two messages of a tranche-key: the budget module is no part of the
/// substitute, and `x/authz` refuses a grant of a message the node does not know as `invalid
/// type`, which the chain does not for these.
fn teach_the_tranche_messages(world: &ExampleWorld) {
    use aura_chain_sdk::aura::budget::v1::{
        MsgDrawBudget, MsgDrawBudgetResponse, MsgSettleTranche, MsgSettleTrancheResponse,
    };

    world.node.answer_message(
        |message: &MsgDrawBudget| message.signer.clone(),
        |_: &MsgDrawBudget| Ok(()),
        |_, _, _| Ok(MsgDrawBudgetResponse::default()),
    );
    world.node.answer_message(
        |message: &MsgSettleTranche| message.signer.clone(),
        |_: &MsgSettleTranche| Ok(()),
        |_, _, _| Ok(MsgSettleTrancheResponse::default()),
    );
}

/// X-31, XV-64 and aura-spec MS-92: the delegation of a tranche-key moves with its periodic
/// allowance, built again from nothing for the new key: the term it had (the grants', which they
/// keep), no
/// total limit, no `period_can_spend` and no `period_reset` the chain set in the replaced
/// key's, and the same period and limit per period. The replaced key's allowance is revoked.
#[scenario]
async fn a_replacement_moves_a_tranche_key_s_periodic_allowance_built_again_for_the_new_key() {
    use aura_chain_sdk::cosmos::feegrant::v1beta1::{AllowedMsgAllowance, PeriodicAllowance};
    use x_ports::chain::TxMessage;
    use x_ports::chain::grants::exec_type_url;
    use x_ports::clock::UnixTime;

    let (world, flow) = world_of_four();
    teach_the_tranche_messages(&world);
    let alice = substitute_public_key("alice").address();
    let gateway = substitute_public_key(GATEWAY).address();
    let ends = UnixTime::parse("2027-01-10T00:00:00Z").unwrap();
    world
        .node
        .set_grant(&alice, &gateway, DRAW_BUDGET, Some(ends));
    world
        .node
        .set_grant(&alice, &gateway, SETTLE_TRANCHE, Some(ends));
    let allowance = |basic: serde_json::Value, extra: serde_json::Value| {
        let mut periodic = json!({
            "basic": basic,
            "period": "86400s",
            "periodSpendLimit": [{"denom": "uakt", "amount": "32000000"}],
        });
        periodic
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let periodic: PeriodicAllowance = serde_json::from_value(periodic).unwrap();
        let inner = TxMessage::of(&periodic).as_any().clone();

        TxMessage::of(&AllowedMsgAllowance {
            allowance: Some(inner),
            allowed_messages: vec![exec_type_url()],
        })
    };
    world.node.set_foreign_allowance(
        &alice,
        &gateway,
        allowance(
            json!({
                "spendLimit": [{"denom": "uakt", "amount": "7000000"}],
                "expiration": "2027-01-10T00:00:00Z",
            }),
            json!({
                "periodCanSpend": [{"denom": "uakt", "amount": "31000000"}],
                "periodReset": "2027-01-02T00:00:00Z",
            }),
        )
        .as_any()
        .clone(),
    );

    flow.call(replace(
        "acme",
        "active",
        "alice",
        "bob",
        json!({"replaced_key": "alice"}),
    ))
    .await
    .unwrap();

    let (ports, _life) = port_set_of(&world).for_call(binding(Vec::new()));
    let reading = ports.chain.reading();
    let bob = substitute_public_key("bob").address();
    let held = reading
        .allowance_of_pair(&bob, &gateway)
        .await
        .unwrap()
        .expect("the new key gives the tranche-key an allowance");
    assert_eq!(
        held.allowance,
        *allowance(json!({"expiration": "2027-01-10T00:00:00Z"}), json!({})).as_any()
    );
    assert!(
        reading
            .allowance_of_pair(&alice, &gateway)
            .await
            .unwrap()
            .is_none(),
        "the replaced key's allowance is revoked"
    );
    let moved = grants_of(&world, "bob").await;
    let mut types: Vec<&str> = moved
        .iter()
        .filter(|(grantee, _)| *grantee == gateway.to_string())
        .map(|(_, message)| message.as_str())
        .collect();
    types.sort_unstable();
    assert_eq!(types, [DRAW_BUDGET, SETTLE_TRANCHE]);
}

/// X-31 and ID-80: the delegation of a key whose scope holds `MsgHostingExec` moves with its
/// `HostingExecAuthorization`: the new active key grants it again with the same list and the same
/// budget subject, and the old key's grant is revoked; the allowance moves too.
#[scenario]
async fn a_replacement_moves_the_hosting_exec_authorization_with_its_list_and_subject() {
    use aura_chain_sdk::aura::budget::v1::{Subject, SubjectKind};
    use x_ports::chain::TxMessage;
    use x_ports::chain::grants::hosting_exec_grant;

    let (world, flow) = world_of_four();
    let alice = substitute_public_key("alice").address();
    let hosting = substitute_public_key(HOSTING).address();
    let subject = Subject {
        kind: SubjectKind::Service as i32,
        id: 1,
    };
    let list: Vec<String> = HOSTED.iter().map(|inner| (*inner).to_owned()).collect();
    world.node.set_allowance(
        &alice,
        &hosting,
        &[("uakt", 1_000_000)],
        None,
        &[x_ports::chain::grants::exec_type_url()],
    );
    let port_set = port_set_of(&world);
    let (ports, _life) = port_set.for_call(binding(vec![x_core::NamedKey {
        label: KeyLabel::parse("alice").unwrap(),
        public_key: substitute_public_key("alice"),
        delegated: None,
    }]));
    let messages = vec![TxMessage::of(&hosting_exec_grant(
        &alice,
        &hosting,
        &list,
        Some(subject),
        None,
    ))];
    let labels = [KeyLabel::parse("alice").unwrap()];
    let estimate = ports
        .chain
        .reading()
        .estimate(&labels, &messages)
        .await
        .unwrap();
    ports
        .chain
        .submit(&labels, messages, &estimate)
        .await
        .unwrap();

    flow.call(replace(
        "acme",
        "active",
        "alice",
        "bob",
        json!({"replaced_key": "alice"}),
    ))
    .await
    .unwrap();

    let held_by = |granter: &'static str| {
        let world = &world;
        async move {
            let (ports, _life) = port_set_of(world).for_call(binding(Vec::new()));

            ports
                .chain
                .reading()
                .grants_of_granter(&substitute_public_key(granter).address())
                .await
                .unwrap()
        }
    };
    assert!(
        held_by("alice").await.is_empty(),
        "the old key's grant is revoked"
    );
    let moved = held_by("bob").await;
    let grant = moved
        .iter()
        .find(|grant| grant.grantee == hosting)
        .unwrap_or_else(|| panic!("no grant to the hosting key: {moved:?}"));
    assert_eq!(
        moved.len(),
        2,
        "also the world's grant of release moves: {moved:?}"
    );
    let authorization = grant.hosting_exec().expect("a HostingExecAuthorization");
    assert_eq!(grant.grantee, hosting);
    assert_eq!(grant.message.as_deref(), Some(HOSTING_EXEC));
    assert_eq!(authorization.msg_type_urls, list);
    assert_eq!(authorization.budget_subject, Some(subject));
    assert_eq!(allowances_of(&world, "alice").await, []);
    assert_eq!(allowances_of(&world, "bob").await.len(), 2);
}

/// The plan of a replacement names a moved `HostingExecAuthorization` as `grant list` does, its
/// authorization, its inner types and its budget subject, and in a step by the subject's name,
/// `acme/ci`; a subject that is gone, a tombstone, or of another organization leaves the whole
/// delegation with the replaced key, and the plan says so and why. A `GenericAuthorization` on
/// `MsgHostingExec`, which x never grants, stays with the replaced key, listed as left untouched.
#[scenario]
async fn a_moved_hosting_exec_authorization_is_named_and_its_deleted_subject_is_refused() {
    use aura_chain_sdk::aura::budget::v1::{Subject, SubjectKind};
    use x_ports::chain::TxMessage;
    use x_ports::chain::grants::hosting_exec_grant;

    let (world, flow) = world_of_four();
    let alice = substitute_public_key("alice").address();
    let hosting = substitute_public_key(HOSTING).address();
    let dave = substitute_public_key("dave").address();
    let ci = world.aura.add_owned_identity("acme/ci", "acme", &dave);
    let list: Vec<String> = HOSTED.iter().map(|inner| (*inner).to_owned()).collect();
    world.node.set_allowance(
        &alice,
        &hosting,
        &[("uakt", 1_000_000)],
        None,
        &[x_ports::chain::grants::exec_type_url()],
    );
    let granted = TxMessage::of(&hosting_exec_grant(
        &alice,
        &hosting,
        &list,
        Some(Subject {
            kind: SubjectKind::Identity as i32,
            id: ci,
        }),
        None,
    ));
    {
        let port_set = port_set_of(&world);
        let (ports, _life) = port_set.for_call(binding(vec![x_core::NamedKey {
            label: KeyLabel::parse("alice").unwrap(),
            public_key: substitute_public_key("alice"),
            delegated: None,
        }]));
        let labels = [KeyLabel::parse("alice").unwrap()];
        let messages = vec![granted];
        let estimate = ports
            .chain
            .reading()
            .estimate(&labels, &messages)
            .await
            .unwrap();
        ports
            .chain
            .submit(&labels, messages, &estimate)
            .await
            .unwrap();
    }
    let query = || {
        flow.call(options(
            "identity.key.query.replace",
            json!({"name": "acme", "role": "active", "new_key": "bob",
                   "new_key_funds": "1000000", "replaced_key": "alice"}),
            Some("alice"),
            Consent::NobodyToAsk,
        ))
    };

    let plan = query().await.unwrap();
    let moved = plan["moved_grants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|grant| grant["message"] == json!(HOSTING_EXEC))
        .unwrap_or_else(|| panic!("no moved MsgHostingExec: {plan}"))
        .clone();
    assert_eq!(
        moved["authorization"],
        json!("/aura.identity.v1.HostingExecAuthorization")
    );
    assert_eq!(moved["hosting_exec_messages"], json!(HOSTED));
    assert_eq!(
        moved["budget_subject"],
        json!({"kind": "identity", "id": ci.to_string()})
    );
    let steps = plan["plan"]["steps"].to_string();
    assert!(steps.contains("the budget of acme/ci"), "{steps}");
    let plain = plan["moved_grants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|grant| grant["message"] == json!(CREATE_SERVICE))
        .cloned();
    if let Some(plain) = plain {
        assert_eq!(
            (&plain["hosting_exec_messages"], &plain["budget_subject"]),
            (&json!([]), &Value::Null)
        );
    }

    // A subject that is gone does not block the move (X-31): the delegation stays with the
    // replaced key, and the plan says so and why, as for a grant that ends too soon.
    world.aura.delete_identity("acme/ci");
    let plan = query().await.unwrap();
    let steps = plan["plan"]["steps"].to_string();
    assert!(
        steps.contains("leave the delegation of") && steps.contains("budget subject"),
        "{steps}"
    );
    assert!(
        !plan["moved_grants"].to_string().contains(HOSTING_EXEC),
        "{plan}"
    );
    flow.call(replace(
        "acme",
        "active",
        "alice",
        "bob",
        json!({"replaced_key": "alice"}),
    ))
    .await
    .unwrap();
    let kept_by_alice = grants_of(&world, "alice").await;
    assert!(
        kept_by_alice
            .iter()
            .any(|(grantee, message)| *grantee == hosting.to_string() && message == HOSTING_EXEC),
        "{kept_by_alice:?}"
    );
    assert!(
        !grants_of(&world, "bob")
            .await
            .iter()
            .any(|(_, message)| message == HOSTING_EXEC)
    );
    assert!(
        allowances_of(&world, "alice")
            .await
            .iter()
            .any(|(grantee, _)| *grantee == hosting.to_string()),
        "the allowance of the delegation stays too"
    );
}

/// A `HostingExecAuthorization` whose budget subject is of another organization leaves its
/// delegation with the replaced key too, and the plan says so; the other delegations move.
#[scenario]
async fn a_foreign_subject_leaves_its_delegation_with_the_replaced_key_and_the_rest_moves() {
    use aura_chain_sdk::aura::budget::v1::{Subject, SubjectKind};
    use x_ports::chain::grants::hosting_exec_grant;

    let (world, flow) = world_of_four();
    let alice = substitute_public_key("alice").address();
    let hosting = substitute_public_key(HOSTING).address();
    let globex = world.aura.identity("globex").unwrap().id;
    let list: Vec<String> = HOSTED.iter().map(|inner| (*inner).to_owned()).collect();
    world.node.set_authorization(
        &alice,
        &hosting,
        HOSTING_EXEC,
        hosting_exec_grant(
            &alice,
            &alice,
            &list,
            Some(Subject {
                kind: SubjectKind::Identity as i32,
                id: globex,
            }),
            None,
        )
        .grant
        .and_then(|grant| grant.authorization)
        .expect("a grant has an authorization"),
    );
    world.node.set_allowance(
        &alice,
        &hosting,
        &[("uakt", 1_000_000)],
        None,
        &[x_ports::chain::grants::exec_type_url()],
    );

    let plan = flow
        .call(options(
            "identity.key.query.replace",
            json!({"name": "acme", "role": "active", "new_key": "bob",
                   "new_key_funds": "1000000", "replaced_key": "alice"}),
            Some("alice"),
            Consent::NobodyToAsk,
        ))
        .await
        .unwrap();
    let steps = plan["plan"]["steps"].to_string();
    assert!(
        steps.contains("leave the delegation of") && steps.contains("another organization"),
        "{steps}"
    );
    // The `leave the delegation` step covers its grants and allowance: no other step lists them.
    let others: Vec<&str> = plan["plan"]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|step| step.as_str())
        .filter(|step| step.contains(&hosting.to_string()))
        .filter(|step| !step.starts_with("leave the delegation of"))
        .filter(|step| step.starts_with("leave"))
        .collect();
    assert!(others.is_empty(), "{others:?}");
    let moved = plan["moved_grants"].to_string();
    assert!(
        !moved.contains(HOSTING_EXEC) && moved.contains(CREATE_SERVICE),
        "{moved}"
    );
    flow.call(replace(
        "acme",
        "active",
        "alice",
        "bob",
        json!({"replaced_key": "alice"}),
    ))
    .await
    .unwrap();
    assert!(
        grants_of(&world, "alice")
            .await
            .iter()
            .any(|(_, message)| message == HOSTING_EXEC)
    );
}

/// A `GenericAuthorization` on `MsgHostingExec`, which x never grants, is no delegation: a
/// replacement leaves it with the replaced key and the plan says so.
#[scenario]
async fn a_generic_authorization_on_hosting_exec_stays_with_the_replaced_key() {
    let (world, flow) = world_of_four();
    let alice = substitute_public_key("alice").address();
    let hosting = substitute_public_key(HOSTING).address();
    world.node.set_grant(&alice, &hosting, HOSTING_EXEC, None);

    let plan = flow
        .call(options(
            "identity.key.query.replace",
            json!({"name": "acme", "role": "active", "new_key": "bob",
                   "new_key_funds": "1000000", "replaced_key": "alice"}),
            Some("alice"),
            Consent::NobodyToAsk,
        ))
        .await
        .unwrap();
    let steps = plan["plan"]["steps"].to_string();
    assert!(
        steps.contains("leave the grant of") || steps.contains("leave untouched"),
        "{steps}"
    );
    assert!(
        !plan["moved_grants"].to_string().contains(HOSTING_EXEC),
        "{plan}"
    );
    flow.call(replace(
        "acme",
        "active",
        "alice",
        "bob",
        json!({"replaced_key": "alice"}),
    ))
    .await
    .unwrap();

    let held_by_alice = grants_of(&world, "alice").await;
    assert!(
        held_by_alice
            .iter()
            .any(|(grantee, message)| *grantee == hosting.to_string() && message == HOSTING_EXEC),
        "{held_by_alice:?}"
    );
    assert!(
        !grants_of(&world, "bob")
            .await
            .iter()
            .any(|(_, message)| message == HOSTING_EXEC)
    );
}

/// Without `--replaced-key` nothing moves, as when the controller replaces a lost or compromised
/// active key: the old key keeps its grants, the plan says so and how to grant the delegated keys
/// again, and the delegated key acts for nobody it holds a grant of until then.
#[scenario]
async fn without_the_replaced_key_nothing_moves_and_the_plan_says_how_to_grant_again() {
    let (world, flow) = world_of_four();

    let plan = flow
        .call(options(
            "identity.key.query.replace",
            json!({"name": "acme", "role": "active", "new_key": "bob", "new_key_funds": "1000000"}),
            Some("alice"),
            Consent::NobodyToAsk,
        ))
        .await
        .unwrap();
    flow.call(replace("acme", "active", "alice", "bob", json!({})))
        .await
        .unwrap();

    assert_eq!(plan["moved_grants"], json!([]));
    assert_eq!(plan["replacement_plan"]["signers"], json!(["alice", "bob"]));
    assert!(
        plan["plan"]["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| {
                let step = step.as_str().unwrap();
                step.contains("move no grant") && step.contains("x grant create --key bob")
            }),
        "{plan}"
    );
    assert_eq!(grants_of(&world, "alice").await.len(), 1);
    assert_eq!(grants_of(&world, "bob").await, []);
    let refused = delegated_creates(&world, ExampleWorld::DELEGATED_KEY, "acme", "after")
        .await
        .unwrap_err();
    assert_eq!(refused.code, "approval_out_of_scope");
}

/// When the current active key is another key than the controller, `--replaced-key` names it, it
/// signs the second transaction third and revokes its delegations there. It must be the chain's
/// current active key. A grant that ends within the margin of the chain's last block is left
/// with it, and the plan says so.
#[scenario]
async fn the_current_active_key_signs_third_and_revokes_its_grants() {
    let (world, flow) = world_of_four();
    let alice = substitute_public_key("alice").address();
    let carol = substitute_public_key("carol").address();
    let deploy = substitute_public_key("deploy").address();
    world.node.set_account(
        &carol,
        NodeAccount::base(9, 0, vec![("uakt".to_owned(), 5_000_000)]),
    );
    world.aura.add_identity("beta-team", &alice, &carol);
    world.node.set_grant(&carol, &deploy, CREATE_SERVICE, None);
    let soon = x_ports::clock::UnixTime {
        seconds: world.node.block_time().seconds + 60,
        nanoseconds: 0,
    };
    world
        .node
        .set_grant(&carol, &deploy, "/cosmos.bank.v1beta1.MsgSend", Some(soon));
    world.node.set_allowance(
        &carol,
        &deploy,
        &[("uakt", 1_000_000)],
        None,
        &["/cosmos.authz.v1beta1.MsgExec".to_owned()],
    );

    let another = flow
        .call(replace(
            "beta-team",
            "active",
            "alice",
            "dave",
            json!({"replaced_key": "bob"}),
        ))
        .await
        .unwrap_err();
    assert_eq!(another.code, "replaced_key_invalid", "{}", another.message);
    assert_eq!(changing_calls(&world), 0);

    let plan = flow
        .call(options(
            "identity.key.query.replace",
            json!({"name": "beta-team", "role": "active", "new_key": "dave",
                   "new_key_funds": "1000000", "replaced_key": "carol"}),
            Some("alice"),
            Consent::NobodyToAsk,
        ))
        .await
        .unwrap();
    assert_eq!(
        plan["replacement_plan"]["signers"],
        json!(["alice", "dave", "carol"])
    );
    assert_eq!(plan["moved_grants"].as_array().unwrap().len(), 1);
    assert!(
        plan["plan"]["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| step.as_str().unwrap().contains("within 10 minutes")),
        "{plan}"
    );
    flow.call(replace(
        "beta-team",
        "active",
        "alice",
        "dave",
        json!({"replaced_key": "carol"}),
    ))
    .await
    .unwrap();

    assert_eq!(changing_calls(&world), 2);
    let shown = flow.call(show("beta-team")).await.unwrap();
    assert_eq!(
        shown["identity"]["active_key"],
        json!(substitute_public_key("dave").address().to_string())
    );
    assert_eq!(
        grants_of(&world, "dave").await,
        [(deploy.to_string(), CREATE_SERVICE.to_owned())]
    );
    assert_eq!(
        grants_of(&world, "carol").await,
        [(
            deploy.to_string(),
            "/cosmos.bank.v1beta1.MsgSend".to_owned()
        )],
        "carol's moved grant is revoked, the one ending soon stays"
    );
    assert_eq!(allowances_of(&world, "carol").await, []);
}

/// A control key's replacement is the offer of the old control key and the acceptance of the
/// new one, signed by both; it moves no grant and takes no `--replaced-key`.
#[scenario]
async fn a_control_key_s_replacement_is_signed_by_the_old_and_the_new_control_key() {
    let (world, flow) = world_of_four();

    let with_replaced = flow
        .call(replace(
            "acme",
            "control",
            "alice",
            "bob",
            json!({"replaced_key": "alice"}),
        ))
        .await
        .unwrap_err();
    assert_eq!(with_replaced.code, "replaced_key_invalid");
    let plan = flow
        .call(options(
            "identity.key.query.replace",
            json!({"name": "acme", "role": "control", "new_key": "bob", "new_key_funds": "1"}),
            Some("alice"),
            Consent::NobodyToAsk,
        ))
        .await
        .unwrap();
    flow.call(replace("acme", "control", "alice", "bob", json!({})))
        .await
        .unwrap();

    assert_eq!(plan["replacement_plan"]["signers"], json!(["alice", "bob"]));
    assert_eq!(plan["moved_grants"], json!([]));
    let steps = plan["plan"]["steps"].to_string();
    assert!(
        steps.contains("the control key of `acme` in the transfer mode ROTATE"),
        "the plan names the mode of the offer (ID-68): {steps}"
    );
    let shown = flow.call(show("acme")).await.unwrap();
    let alice = substitute_public_key("alice").address().to_string();
    assert_eq!(
        shown["identity"]["control_key"],
        json!(substitute_public_key("bob").address().to_string())
    );
    assert_eq!(shown["identity"]["active_key"], json!(alice));
    assert_eq!(grants_of(&world, "alice").await.len(), 1);
}

/// Every refusal of a replacement the plan can see comes before anything is signed.
#[scenario]
async fn a_replacement_that_does_not_check_is_refused_before_anything_is_signed() {
    let (world, flow) = world_of_four();
    world.aura.add_identity(
        "initech",
        &substitute_public_key("initech-control").address(),
        &substitute_public_key("carol").address(),
    );
    world.aura.add_owned_identity(
        "acme/agent",
        "acme",
        &substitute_public_key("dave").address(),
    );
    let cases = [
        (
            replace("acme", "active", "bob", "dave", json!({})),
            "not_control_key",
        ),
        (
            replace("acme", "active", "alice", "release", json!({})),
            "new_key_delegated",
        ),
        (
            replace("acme", "active", "alice", "carol", json!({})),
            "new_key_in_use",
        ),
        (
            replace("acme", "active", "alice", "alice", json!({})),
            "new_key_in_use",
        ),
        (
            replace("acme", "control", "alice", "alice", json!({})),
            "new_key_in_use",
        ),
        (
            replace(
                "acme",
                "active",
                "alice",
                "dave",
                json!({"new_key_funds": "0"}),
            ),
            "new_key_funds_invalid",
        ),
        (
            replace("nobody-here", "active", "alice", "dave", json!({})),
            "identity_not_found",
        ),
        (
            replace("acme/agent", "control", "alice", "bob", json!({})),
            "identity_not_top_level",
        ),
        // `alice` holds 1000000000 uakt: the transfer alone passes its simulation, the transfer
        // and both fees do not fit.
        (
            replace(
                "acme",
                "active",
                "alice",
                "bob",
                json!({"new_key_funds": "999995000"}),
            ),
            "controller_funds_insufficient",
        ),
    ];

    for (call, code) in cases {
        let request = call.request.clone();
        let refused = flow.call(call).await.unwrap_err();

        assert_eq!(refused.code, code, "{request}: {}", refused.message);
    }
    assert_eq!(changing_calls(&world), 0);
}

/// An owned identity's active key is replaced by its owner's active key, its controller.
#[scenario]
async fn an_owned_identity_s_active_key_is_replaced_by_its_owner_s_active_key() {
    let (world, flow) = world_of_four();
    world.aura.add_owned_identity(
        "acme/agent",
        "acme",
        &substitute_public_key("carol").address(),
    );

    flow.call(replace("acme/agent", "active", "alice", "dave", json!({})))
        .await
        .unwrap();

    let shown = flow.call(show("acme/agent")).await.unwrap();
    assert_eq!(
        shown["identity"]["active_key"],
        json!(substitute_public_key("dave").address().to_string())
    );
    assert_eq!(changing_calls(&world), 2);
}

/// After the first transaction, a simulation of the replacement above the plan's assumption
/// signs nothing more, and a signer's refusal of the second is `key_not_replaced`; both say that
/// the new key holds its funds.
#[scenario]
async fn after_the_funding_a_replacement_that_cannot_go_says_the_new_key_holds_its_funds() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    world.node.script_simulated_gas(vec![100_000, 50_000_000]);

    let over = flow
        .call(replace("acme", "active", "alice", "bob", json!({})))
        .await
        .unwrap_err();

    assert_eq!(
        over.code, "replacement_gas_over_expected",
        "{}",
        over.message
    );
    assert!(
        over.message.contains("received 1000000 uakt"),
        "{}",
        over.message
    );
    assert_eq!(changing_calls(&world), 1);

    let refusing = ExampleWorld::new();
    let simple = SimplePorts {
        signer: Rc::new(BobSaysNo(SubstituteSigner::with_keys(&["alice", "bob"]))),
        ..refusing.simple_ports()
    };
    let flow = CallFlow::new(simple, refusing.networks()).mount::<XIdentityRouter>();
    let refused = flow
        .call(replace("acme", "active", "alice", "bob", json!({})))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "key_not_replaced", "{}", refused.message);
    assert!(
        refused.message.contains("approval_refused"),
        "{}",
        refused.message
    );
    assert_eq!(changing_calls(&refusing), 1);
    let shown = flow.call(show("acme")).await.unwrap();
    assert_eq!(
        shown["identity"]["active_key"],
        json!(substitute_public_key("alice").address().to_string())
    );
}

/// The chain would refuse a moved allowance after the funding when the new key gives a moved
/// delegated key a fee allowance already (a pair holds one); the plan refuses it first.
#[scenario]
async fn a_new_key_that_gives_a_moved_delegation_an_allowance_is_refused() {
    let exec = ["/cosmos.authz.v1beta1.MsgExec".to_owned()];
    let dave = substitute_public_key("dave").address();
    let release = substitute_public_key(ExampleWorld::DELEGATED_KEY).address();
    let with_alice = json!({"replaced_key": "alice"});

    let (giving, flow) = world_of_four();
    giving
        .node
        .set_allowance(&dave, &release, &[("uakt", 1_000)], None, &exec);
    let gives = flow
        .call(replace("acme", "active", "alice", "dave", with_alice))
        .await
        .unwrap_err();
    assert_eq!(gives.code, "new_key_in_use", "{}", gives.message);
    assert!(gives.message.contains("gives"), "{}", gives.message);
    assert_eq!(changing_calls(&giving), 0);
}
