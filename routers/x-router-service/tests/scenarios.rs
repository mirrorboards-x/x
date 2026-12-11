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
//! - the deposit comes from the hosting account of the identity's organization (SV-9): the plan
//!   names that account, also for an identity in a namespace, the creation takes the deposit from
//!   it and the fee from the signer, and an account that spends less than the deposit is
//!   `hosting_account_funds_insufficient`, before anything is signed, but only after the
//!   simulation failed for lack of funds: any other refusal, of a grant or of the module, keeps
//!   the keeper's order and comes first;
//! - a plan whose fee changed after the person saw it signs nothing;
//! - a delegated key of `acme` creates a service as `acme`'s active key, through its grant and
//!   with its fee paid by the active key's allowance; without a grant it signs nothing, and a
//!   delegated key of an identity the chain has not is refused before the operation runs;
//! - a list follows its pages to the end.

use std::rc::Rc;

use serde_json::{Value, json};
use x_core::network::LOCALNET;
use x_core::{Cancellation, Delegation, KeyLabel, Network};
use x_flow::{CallFlow, CallOptions, Consent, ConsentAnswer, PersonAtHost, example_calls};
use x_ports::network::HttpAnswer;
use x_ports::port_set::SimplePorts;
use x_ports_substitute::SubstituteSigner;
use x_ports_substitute::chain_node::NodeAccount;
use x_ports_substitute::network::{ReceivedCall, ServerAnswer, SubstituteServer};
use x_ports_substitute::signer::substitute_public_key;
use x_ports_substitute::{ExampleWorld, SubstituteNode};
use x_router_service::XServiceRouter;
use x_scenario::scenario;

/// The type URLs of the messages a delegated key carries and of its `MsgExec`.
const CREATE_SERVICE: &str = "/aura.service.v1.MsgCreateService";
const EXEC: &str = "/cosmos.authz.v1beta1.MsgExec";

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

/// A flow on the world whose signer holds `alice`, `bob` and the delegated key `deploy` of the
/// identity `identity`, which may create services.
fn flow_with_deploy(world: &ExampleWorld, identity: &str) -> CallFlow {
    let signer = SubstituteSigner::with_keys(&["alice", "bob"]).delegating(
        "deploy",
        Delegation {
            identity: identity.to_owned(),
            messages: vec![CREATE_SERVICE.to_owned()],
            hosting_exec_messages: Vec::new(),
        },
    );
    let simple = SimplePorts {
        signer: Rc::new(signer),
        ..world.simple_ports()
    };

    CallFlow::new(simple, world.networks()).mount::<XServiceRouter>()
}

/// A delegated key of `acme` acts for `acme`'s active key, `alice`, which the flow reads from
/// the chain: the plan's check that the acting key is the identity's active key passes through
/// it, `MsgCreateService` names `alice` as its signer, and the chain runs it under `alice`'s
/// grant with the fee from `alice`'s allowance, so `deploy` pays nothing. Without the grant, the
/// chain port refuses with `approval_out_of_scope` before anything is simulated.
#[scenario]
async fn a_delegated_key_creates_a_service_as_the_identity_s_active_key() {
    let world = ExampleWorld::new();
    let flow = flow_with_deploy(&world, "acme");
    let alice = substitute_public_key("alice").address();
    let deploy = substitute_public_key("deploy").address();

    let refused = flow
        .call(create("acme:agent", HASH, "deploy"))
        .await
        .unwrap_err();
    assert_eq!(refused.code, "approval_out_of_scope", "{}", refused.message);
    assert_eq!(simulations(&world), 0);
    assert!(world.network.calls().iter().all(|call| !call.changing));

    world.node.set_grant(&alice, &deploy, CREATE_SERVICE, None);
    world.node.set_allowance(
        &alice,
        &deploy,
        &[("uakt", 1_000_000)],
        None,
        &[EXEC.to_owned()],
    );
    let plan = flow
        .call(options(
            "service.query.create",
            json!({"address": "acme:agent", "kind": "xagent", "capabilities_hash": HASH}),
            Some("deploy"),
        ))
        .await
        .unwrap();
    let created = flow
        .call(create("acme:agent", HASH, "deploy"))
        .await
        .unwrap();

    assert_eq!(plan["signer"], json!(alice.to_string()));
    assert_eq!(created["address"], json!("acme:agent"));
    let deploy_account = world.node.account(&deploy).unwrap();
    assert_eq!(deploy_account.sequence, 1);
    assert!(
        deploy_account.balances.is_empty(),
        "{:?}",
        deploy_account.balances
    );
    let fee = world.node.delivered_fees().pop().unwrap();
    assert_eq!(fee.granter, alice.to_string());
}

/// A delegated key whose identity the chain does not have acts for nobody: the flow refuses
/// before the operation runs, and nothing is simulated or sent.
#[scenario]
async fn a_delegated_key_of_an_identity_the_chain_has_not_is_refused() {
    let world = ExampleWorld::new();
    let flow = flow_with_deploy(&world, "nobody-here");

    let refused = flow
        .call(create("acme:agent", HASH, "deploy"))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "approval_out_of_scope");
    assert!(
        refused.message.contains("no identity nobody-here"),
        "{}",
        refused.message
    );
    assert_eq!(simulations(&world), 0);
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

/// How many simulations reached the node.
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

/// The spendable uakt of the account `address` on the world's node, 0 for one it has not.
fn uakt_of(world: &ExampleWorld, address: &x_core::Address) -> u128 {
    world
        .node
        .account(address)
        .and_then(|account| {
            account
                .balances
                .iter()
                .find(|(denom, _)| denom == "uakt")
                .map(|(_, amount)| *amount)
        })
        .unwrap_or(0)
}

fn plan_of(address: &str, key: &str) -> CallOptions {
    let request = json!({"address": address, "kind": "xagent", "capabilities_hash": HASH});

    options("service.query.create", request, Some(key))
}

/// SV-9: the plan names the hosting account of the organization the deposit is taken from, whose
/// address is derived from its identifier (ID-73), `acme`'s for `acme` and for an identity in its
/// space; the person is told it is not the signer's.
#[scenario]
async fn the_plan_names_the_hosting_account_the_deposit_comes_from() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/ci", "acme", &bob);
    let flow = flow_on(&world);
    let hosting = x_ports::chain::identity::hosting_account(1).to_string();

    for (address, key) in [("acme:agent", "alice"), ("acme/ci:agent", "bob")] {
        let plan = flow.call(plan_of(address, key)).await.unwrap();

        assert_eq!(plan["hosting_account"], json!(hosting), "{address}");
        let steps = plan["plan"]["steps"].as_array().unwrap();
        let deposit_step = steps
            .iter()
            .filter_map(Value::as_str)
            .find(|step| step.contains("deposit"))
            .unwrap();
        assert!(
            deposit_step.contains(&hosting) && deposit_step.contains("1000000 uakt"),
            "{deposit_step}"
        );
        assert!(deposit_step.contains("hosting account"), "{deposit_step}");
    }
}

/// SV-9: the deposit leaves the hosting account, and the signer pays the fee only; an account
/// that spends less than the deposit, one uakt or all of it, is
/// `hosting_account_funds_insufficient` with the address, the deposit and the balance, in the
/// plan and in the command, and nothing is signed or sent.
#[scenario]
async fn a_hosting_account_that_spends_less_than_the_deposit_refuses_before_anything_is_signed() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let hosting = x_ports::chain::identity::hosting_account(1);
    let alice = substitute_public_key("alice").address();

    for balance in [999_999, 0] {
        world.node.set_account(
            &hosting,
            NodeAccount::base(9, 0, vec![("uakt".to_owned(), balance)]),
        );
        for call in [
            plan_of("acme:agent", "alice"),
            create("acme:agent", HASH, "alice"),
        ] {
            let operation = call.operation_id.clone();
            let refused = flow.call(call).await.unwrap_err();

            assert_eq!(
                (refused.code.as_str(), refused.error_type.as_str()),
                ("hosting_account_funds_insufficient", "conflict"),
                "{operation}: {}",
                refused.message
            );
            for part in [
                hosting.as_str(),
                "1000000 uakt",
                &format!("{balance} uakt"),
                "funded",
            ] {
                assert!(
                    refused.message.contains(part),
                    "{part}: {}",
                    refused.message
                );
            }
        }
        assert!(world.network.calls().iter().all(|call| !call.changing));
    }

    world.node.set_account(
        &hosting,
        NodeAccount::base(9, 0, vec![("uakt".to_owned(), 1_000_000)]),
    );
    let before = uakt_of(&world, &alice);
    flow.call(create("acme:agent", HASH, "alice"))
        .await
        .unwrap();

    assert_eq!(uakt_of(&world, &hosting), 0);
    let paid = before - uakt_of(&world, &alice);
    assert!(
        paid > 0 && paid < 1_000_000,
        "the signer paid {paid}: the fee only"
    );
}

/// The hosting account is asked only when the simulation failed for lack of funds, so every
/// other refusal comes in the keeper's order even when the account is empty: a delegated key
/// without a grant is `approval_out_of_scope` before anything is simulated, a kind the module
/// takes not is `kind_invalid`, and a signer that cannot pay the fee, while the account holds the
/// deposit, gets the chain's own refusal.
#[scenario]
async fn only_a_simulation_short_of_funds_asks_the_hosting_account() {
    let world = ExampleWorld::new();
    let hosting = x_ports::chain::identity::hosting_account(1);
    world
        .node
        .set_account(&hosting, NodeAccount::base(9, 0, Vec::new()));
    let flow = flow_with_deploy(&world, "acme");

    let no_grant = flow
        .call(create("acme:agent", HASH, "deploy"))
        .await
        .unwrap_err();
    assert_eq!(
        no_grant.code, "approval_out_of_scope",
        "{}",
        no_grant.message
    );

    let request = json!({"address": "acme:agent", "kind": "bogus", "capabilities_hash": HASH});
    let bad_kind = flow
        .call(options("service.command.create", request, Some("alice")))
        .await
        .unwrap_err();
    assert_eq!(bad_kind.code, "kind_invalid", "{}", bad_kind.message);

    world.node.set_account(
        &hosting,
        NodeAccount::base(9, 0, vec![("uakt".to_owned(), 1_000_000)]),
    );
    let alice = substitute_public_key("alice").address();
    world
        .node
        .set_account(&alice, NodeAccount::base(7, 3, Vec::new()));
    let broke = flow
        .call(create("acme:agent", HASH, "alice"))
        .await
        .unwrap_err();
    assert_eq!(broke.code, "chain_refused", "{}", broke.message);
    assert!(world.network.calls().iter().all(|call| !call.changing));
}

/// An identity in a namespace is short through the account of its organization: the message
/// names `acme`, not the identity, and `acme`'s account.
#[scenario]
async fn an_identity_in_a_namespace_is_short_through_the_account_of_its_organization() {
    let world = ExampleWorld::new();
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/ci", "acme", &bob);
    world.node.set_account(
        &x_ports::chain::identity::hosting_account(1),
        NodeAccount::base(9, 0, vec![("uakt".to_owned(), 5)]),
    );
    let flow = flow_on(&world);

    let refused = flow
        .call(create("acme/ci:agent", HASH, "bob"))
        .await
        .unwrap_err();

    assert_eq!(refused.code, "hosting_account_funds_insufficient");
    let hosting = x_ports::chain::identity::hosting_account(1).to_string();
    for part in [
        "organization acme,",
        hosting.as_str(),
        "1000000 uakt",
        "5 uakt",
    ] {
        assert!(
            refused.message.contains(part),
            "{part}: {}",
            refused.message
        );
    }
}
