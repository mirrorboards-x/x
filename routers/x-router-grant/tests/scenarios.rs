//! Scenarios of the router `grant` through the call flow, on the substitute ports of the world
//! of the examples. Every scenario runs natively and as WASM from this one source:
//! `bin/test-scenarios.sh routers/x-router-grant`.
//!
//! - every example gives its response;
//! - `grant create` grants each type of the delegated key's scope until the term or until
//!   revoked and an allowance for its `MsgExec` without a term, in one transaction of the acting
//!   key; the delegated key then acts through the chain port, and once the host's clock passes
//!   the term the chain port refuses it before anything is simulated;
//! - `grant create` refuses a grantee that is no address or no delegated key of the acting key's
//!   identity, an acting key that is the active key of no identity, a spend limit that is no
//!   positive amount of the fee denomination and a term that is no RFC 3339 time or has passed,
//!   before anything is signed;
//! - an allowance of the pair with an expiration the chain has not passed is
//!   `allowance_expiry_pending` for `grant create` and `grant renew`, since `x/feegrant` v0.2.0
//!   would delete the allowance granted again at that time; once the chain passed it, the
//!   allowance granted again survives the old expiration;
//! - `grant renew` grants every grant of the acting key again with the new term and each
//!   grantee's allowance with the new limit, or only those of one grantee; without a grant it is
//!   `grant_not_found`;
//! - `grant revoke` revokes every grant of the pair and its allowance in one transaction;
//!   without either it is `grant_not_found`;
//! - `grant list` lists one side, granter or grantee, and refuses neither or both;
//! - `grant renew` touches only the delegations x gives and lists the rest as untouched, and
//!   `grant revoke` revokes a grant by the type of messages it allows, never by its
//!   authorization's type, and leaves one whose type x cannot derive.

use std::rc::Rc;
use std::time::Duration;

use aura_chain_sdk::aura::service::v1::MsgCreateService;
use aura_chain_sdk::cosmos::bank::v1beta1::SendAuthorization;
use serde_json::{Value, json};
use x_core::network::LOCALNET;
use x_core::{
    CallContext, CallContextOptions, Cancellation, Delegation, Failure, KeyLabel, NamedKey, Network,
};
use x_flow::{CallFlow, CallOptions, Consent, PersonAtHost, example_calls};
use x_ports::chain::TxMessage;
use x_ports::chain::grants::exec_type_url;
use x_ports::clock::{Clock as _, UnixTime};
use x_ports::port_set::{CallBinding, PortSet, SimplePorts};
use x_ports_substitute::signer::substitute_public_key;
use x_ports_substitute::{ExampleWorld, SubstituteSigner};
use x_router_grant::XGrantRouter;
use x_scenario::scenario;

const CREATE_SERVICE: &str = "/aura.service.v1.MsgCreateService";
const SEND: &str = "/cosmos.bank.v1beta1.MsgSend";

/// An authorization x cannot read: the staking module's, which `aura-chain-sdk` does not have.
const STAKE_AUTHORIZATION: &str = "/cosmos.staking.v1beta1.StakeAuthorization";

/// The delegated key of the scenarios, of `acme`, which no grant names yet.
const DEPLOY: &str = "deploy";

/// The term of the scenarios' grants, after the steered clock's start.
const TERM: &str = "2027-01-10T00:00:00Z";

/// The signer of the world with the delegated key `deploy` of `acme`, which may create
/// services and send coins.
fn signer_with_deploy() -> SubstituteSigner {
    SubstituteSigner::with_keys(&["alice", "bob"]).delegating(
        DEPLOY,
        Delegation {
            identity: "acme".to_owned(),
            messages: vec![CREATE_SERVICE.to_owned(), SEND.to_owned()],
        },
    )
}

fn simple_ports(world: &ExampleWorld) -> SimplePorts {
    SimplePorts {
        signer: Rc::new(signer_with_deploy()),
        ..world.simple_ports()
    }
}

fn flow_on(world: &ExampleWorld) -> CallFlow {
    CallFlow::new(simple_ports(world), world.networks()).mount::<XGrantRouter>()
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

fn address(label: &str) -> String {
    substitute_public_key(label).address().to_string()
}

/// How many transactions reached the node.
fn broadcasts(world: &ExampleWorld) -> usize {
    world
        .network
        .calls()
        .iter()
        .filter(|call| call.changing)
        .count()
}

/// The grants and allowances of `alice`, as `grant list` gives them.
async fn listed(flow: &CallFlow) -> Value {
    flow.call(options(
        "grant.query.list",
        json!({"granter": address("alice")}),
        None,
    ))
    .await
    .unwrap()
}

/// The delegated key `deploy` creates the service `acme:<name>` through the chain port, as the
/// router `service` does: the flow's resolution of the key it acts for, then one `MsgExec`.
async fn deploy_creates(world: &ExampleWorld, name: &str) -> Result<(), Failure> {
    let port_set = PortSet::new(simple_ports(world));
    let context = |keys: Vec<NamedKey>| {
        Rc::new(CallContext::new(CallContextOptions {
            acting_key: None,
            named_keys: keys,
            cancellation: Cancellation::new(),
        }))
    };
    let label = KeyLabel::parse(DEPLOY).unwrap();
    let (reading, _reading_life) = port_set.for_call(CallBinding {
        network: Network::built_in(LOCALNET),
        context: context(Vec::new()),
    });
    let delegated = reading
        .chain
        .reading()
        .delegated(
            &label,
            Delegation {
                identity: "acme".to_owned(),
                messages: vec![CREATE_SERVICE.to_owned(), SEND.to_owned()],
            },
        )
        .await?;
    let acts_for = delegated.acts_for.to_string();
    let key = NamedKey {
        label: label.clone(),
        public_key: substitute_public_key(DEPLOY),
        delegated: Some(delegated),
    };
    let (ports, _life) = port_set.for_call(CallBinding {
        network: Network::built_in(LOCALNET),
        context: context(vec![key]),
    });
    let messages = vec![TxMessage::of(&MsgCreateService {
        signer: acts_for,
        name: name.to_owned(),
        kind: "xmcp".to_owned(),
        capabilities_hash: vec![7; 32].into(),
        sealed: false,
    })];
    let labels = [label];
    let estimate = ports.chain.reading().estimate(&labels, &messages).await?;
    ports.chain.submit(&labels, messages, &estimate).await?;

    Ok(())
}

#[scenario]
async fn every_example_gives_its_response() {
    let operations = CallFlow::new(ExampleWorld::new().simple_ports(), Vec::new())
        .mount::<XGrantRouter>()
        .operations();

    for example in example_calls(&operations) {
        let world = ExampleWorld::new();
        let flow = CallFlow::new(world.simple_ports(), world.networks()).mount::<XGrantRouter>();

        let options = example.options(ExampleWorld::NETWORK, ExampleWorld::KEY);
        let response = flow.call(options).await.unwrap();

        assert_eq!(
            response, example.response,
            "{} {}",
            example.operation_id, example.name
        );
    }
}

/// `grant create` in one transaction of the active key: a grant of each type of the scope until
/// the term, an allowance of the spend limit for `MsgExec` alone and without a term. The
/// delegated key acts through them, and once the host's clock passes the term, before the
/// chain's next block does, the chain port refuses it with nothing simulated.
#[scenario]
async fn a_grant_lets_the_delegated_key_act_until_its_term_by_the_host_s_clock() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let request =
        json!({"grantee": address(DEPLOY), "spend_limit": "2000000uakt", "expires": TERM});

    let refused = deploy_creates(&world, "before").await.unwrap_err();
    assert_eq!(refused.code, "approval_out_of_scope");
    let plan = flow
        .call(options(
            "grant.query.create",
            request.clone(),
            Some("alice"),
        ))
        .await
        .unwrap();
    assert_eq!(broadcasts(&world), 0);
    let created = flow
        .call(options("grant.command.create", request, Some("alice")))
        .await
        .unwrap();

    assert_eq!(broadcasts(&world), 1);
    assert_eq!(plan["revoked_allowance"], Value::Null);
    assert_eq!(
        plan["expiration"],
        json!({"kind": "at", "time": "2027-01-10T00:00:00.000000000Z"})
    );
    assert_eq!(created["messages"], json!([CREATE_SERVICE, SEND]));
    let deploy = address(DEPLOY);
    let list = listed(&flow).await;
    let grants: Vec<&Value> = list["grants"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|grant| grant["grantee"] == json!(deploy))
        .collect();
    assert_eq!(grants.len(), 2);
    assert!(grants.iter().all(|grant| grant["expiration"]
        == json!({"kind": "at", "time": "2027-01-10T00:00:00.000000000Z"})));
    let allowance = list["allowances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|allowance| allowance["grantee"] == json!(deploy))
        .unwrap()
        .clone();
    assert_eq!(
        allowance,
        json!({
            "granter": address("alice"),
            "grantee": deploy,
            "spend_limit": "2000000uakt",
            "expiration": {"kind": "until_revoked"},
            "allowed_messages": [exec_type_url()],
        })
    );

    deploy_creates(&world, "agent").await.unwrap();

    let term = UnixTime::parse(TERM).unwrap();
    let now = world.clock.now();
    world
        .clock
        .advance(Duration::from_secs((term.seconds - now.seconds) as u64));
    let expired = deploy_creates(&world, "later").await.unwrap_err();
    assert_eq!(expired.code, "approval_out_of_scope");
    assert!(expired.message.contains("expired"), "{}", expired.message);
}

/// Every refusal of `grant create` comes before anything is signed.
#[scenario]
async fn a_grant_that_does_not_check_is_refused_before_anything_is_signed() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let create =
        |key: &str, request: Value| flow.call(options("grant.command.create", request, Some(key)));
    let deploy = address(DEPLOY);
    let with = |fields: Value| {
        let mut request = json!({"grantee": deploy, "spend_limit": "1uakt"});
        request
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        request
    };
    let cases = [
        (
            "alice",
            with(json!({"grantee": address("bob")})),
            "grantee_not_delegated",
        ),
        (
            "alice",
            with(json!({"grantee": "cosmos1nobody"})),
            "address_invalid",
        ),
        ("bob", with(json!({})), "not_active_key"),
        (
            "alice",
            with(json!({"spend_limit": "0uakt"})),
            "spend_limit_invalid",
        ),
        (
            "alice",
            with(json!({"spend_limit": "5"})),
            "spend_limit_invalid",
        ),
        (
            "alice",
            with(json!({"spend_limit": "5uatom"})),
            "spend_limit_invalid",
        ),
        (
            "alice",
            with(json!({"spend_limit": "5uakt,6uakt"})),
            "spend_limit_invalid",
        ),
        (
            "alice",
            with(json!({"expires": "2026-12-01T00:00:00Z"})),
            "expires_invalid",
        ),
        (
            "alice",
            with(json!({"expires": "next month"})),
            "expires_invalid",
        ),
    ];

    for (key, request, code) in cases {
        let refused = create(key, request.clone()).await.unwrap_err();

        assert_eq!(refused.code, code, "{request}: {}", refused.message);
    }
    assert_eq!(broadcasts(&world), 0);
}

/// An allowance of the pair that ends after the chain's last block keeps its expiration queued
/// in `x/feegrant` v0.2.0 through a revocation, so `grant create` and `grant renew` refuse to
/// grant it again. Once a block passed the expiration, which removed it, the allowance granted
/// again outlives the old expiration.
#[scenario]
async fn an_allowance_whose_expiration_the_chain_still_queues_is_not_granted_again() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let alice = substitute_public_key("alice").address();
    let deploy = substitute_public_key(DEPLOY).address();
    let ends = UnixTime {
        seconds: world.node.block_time().seconds + 3_600,
        nanoseconds: 0,
    };
    world.node.set_grant(&alice, &deploy, CREATE_SERVICE, None);
    world.node.set_allowance(
        &alice,
        &deploy,
        &[("uakt", 1_000_000)],
        Some(ends),
        &[exec_type_url()],
    );

    let create = json!({"grantee": deploy.to_string(), "spend_limit": "2000000uakt"});
    let renew = json!({"spend_limit": "2000000uakt", "grantee": deploy.to_string()});
    for (operation, request) in [
        ("grant.query.create", create.clone()),
        ("grant.command.create", create.clone()),
        ("grant.command.renew", renew),
    ] {
        let refused = flow
            .call(options(operation, request, Some("alice")))
            .await
            .unwrap_err();

        assert_eq!(refused.code, "allowance_expiry_pending", "{operation}");
        assert!(
            refused.message.contains(&ends.to_string()),
            "{}",
            refused.message
        );
    }
    assert_eq!(broadcasts(&world), 0);

    world.node.commit_block_at(UnixTime {
        seconds: ends.seconds + 1,
        nanoseconds: 0,
    });
    flow.call(options("grant.command.create", create, Some("alice")))
        .await
        .unwrap();
    world.node.commit_block_at(UnixTime {
        seconds: ends.seconds + 3_600,
        nanoseconds: 0,
    });

    let allowances = listed(&flow).await["allowances"].clone();
    assert!(
        allowances
            .as_array()
            .unwrap()
            .iter()
            .any(
                |allowance| allowance["grantee"] == json!(deploy.to_string())
                    && allowance["spend_limit"] == json!("2000000uakt")
            ),
        "{allowances}"
    );
}

/// `grant renew` grants every delegation of the acting key again, its grants with the new term
/// and its allowance with the new limit, in one transaction, or only the one of `--grantee`; a
/// key with no delegation has nothing to renew.
#[scenario]
async fn a_renewal_grants_every_grant_again_with_the_new_term_and_limit() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let alice = substitute_public_key("alice").address();
    let deploy = substitute_public_key(DEPLOY).address();
    world.node.set_grant(&alice, &deploy, CREATE_SERVICE, None);
    world.node.set_allowance(
        &alice,
        &deploy,
        &[("uakt", 1_000_000)],
        None,
        &[exec_type_url()],
    );

    let only_deploy = flow
        .call(options(
            "grant.command.renew",
            json!({"spend_limit": "3000000uakt", "expires": TERM, "grantee": deploy.to_string()}),
            Some("alice"),
        ))
        .await
        .unwrap();
    assert_eq!(broadcasts(&world), 1);
    assert_eq!(only_deploy["grants"].as_array().unwrap().len(), 1);
    let list = listed(&flow).await;
    let term = |grantee: &str| {
        list["grants"]
            .as_array()
            .unwrap()
            .iter()
            .find(|grant| grant["grantee"] == json!(grantee))
            .unwrap()["expiration"]
            .clone()
    };
    assert_eq!(
        term(deploy.as_str()),
        json!({"kind": "at", "time": "2027-01-10T00:00:00.000000000Z"})
    );
    assert_eq!(term(&address("release")), json!({"kind": "until_revoked"}));

    let every = flow
        .call(options(
            "grant.command.renew",
            json!({"spend_limit": "4000000uakt"}),
            Some("alice"),
        ))
        .await
        .unwrap();
    assert_eq!(broadcasts(&world), 2);
    let limits: Vec<&Value> = every["allowances"]
        .as_array()
        .unwrap()
        .iter()
        .map(|allowance| &allowance["spend_limit"])
        .collect();
    assert_eq!(limits, [&json!("4000000uakt"), &json!("4000000uakt")]);
    let list = listed(&flow).await;
    assert!(
        list["grants"]
            .as_array()
            .unwrap()
            .iter()
            .all(|grant| grant["expiration"] == json!({"kind": "until_revoked"})),
        "{list}"
    );

    let nothing = flow
        .call(options(
            "grant.command.renew",
            json!({"spend_limit": "1uakt"}),
            Some("bob"),
        ))
        .await
        .unwrap_err();
    assert_eq!(nothing.code, "grant_not_found");
    assert_eq!(broadcasts(&world), 2);
}

/// `grant revoke` revokes every grant of the pair and its allowance in one transaction; then
/// there is nothing left to revoke.
#[scenario]
async fn a_revocation_ends_every_grant_of_the_pair_and_its_allowance() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let release = address("release");
    let request = json!({"grantee": release});

    let revoked = flow
        .call(options(
            "grant.command.revoke",
            request.clone(),
            Some("alice"),
        ))
        .await
        .unwrap();

    assert_eq!(broadcasts(&world), 1);
    assert_eq!(revoked["messages"], json!([CREATE_SERVICE]));
    assert_eq!(revoked["allowance_revoked"], json!(true));
    assert_eq!(listed(&flow).await, json!({"grants": [], "allowances": []}));
    let again = flow
        .call(options("grant.command.revoke", request, Some("alice")))
        .await
        .unwrap_err();
    assert_eq!(again.code, "grant_not_found");
    let invalid = flow
        .call(options(
            "grant.command.revoke",
            json!({"grantee": "cosmos1nobody"}),
            Some("alice"),
        ))
        .await
        .unwrap_err();
    assert_eq!(invalid.code, "address_invalid");
    assert_eq!(broadcasts(&world), 1);
}

/// `grant list` lists one side: the grants a granter gives, or a grantee holds.
#[scenario]
async fn a_list_is_of_one_side() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let list = |request: Value| flow.call(options("grant.query.list", request, None));

    let of_the_grantee = list(json!({"grantee": address("release")})).await.unwrap();
    let of_the_granter = listed(&flow).await;
    let of_nobody = list(json!({"granter": address("bob")})).await.unwrap();

    assert_eq!(of_the_grantee, of_the_granter);
    assert_eq!(of_nobody, json!({"grants": [], "allowances": []}));
    for request in [
        json!({}),
        json!({"granter": address("alice"), "grantee": address("bob")}),
    ] {
        let refused = list(request).await.unwrap_err();

        assert_eq!(refused.code, "granter_or_grantee_required");
    }
}

/// `grant renew` touches only the delegations x gives: a key that holds from the acting key a fee
/// allowance for `MsgExec` alone, and that pair's `GenericAuthorization` grants. `bob`, which
/// holds a `GenericAuthorization`, a `SendAuthorization`, a staking authorization and a plain
/// allowance from `alice`, keeps them all, listed as untouched. `grant revoke` of `bob` revokes
/// the `GenericAuthorization` by its message and the `SendAuthorization` by `MsgSend`, never by
/// the authorization's own type, revokes the allowance, and leaves the staking authorization, whose
/// messages x cannot derive, listed as not revocable.
#[scenario]
async fn renew_and_revoke_touch_only_what_they_can_name() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let alice = substitute_public_key("alice").address();
    let bob = substitute_public_key("bob").address();
    let send = SendAuthorization {
        spend_limit: Vec::new(),
        allow_list: Vec::new(),
    };
    world.node.set_grant(&alice, &bob, CREATE_SERVICE, None);
    let send = TxMessage::of(&send).as_any().clone();
    let mut stake = send.clone();
    stake.type_url = STAKE_AUTHORIZATION.to_owned();
    world.node.set_authorization(&alice, &bob, SEND, send);
    world
        .node
        .set_authorization(&alice, &bob, "/cosmos.staking.v1beta1.MsgDelegate", stake);
    world
        .node
        .set_allowance(&alice, &bob, &[("uakt", 1_000)], None, &[]);

    let renewed = flow
        .call(options(
            "grant.query.renew",
            json!({"spend_limit": "3000000uakt"}),
            Some("alice"),
        ))
        .await
        .unwrap();
    assert_eq!(renewed["grants"].as_array().unwrap().len(), 1);
    assert_eq!(renewed["grants"][0]["grantee"], json!(address("release")));
    assert_eq!(renewed["untouched_grants"].as_array().unwrap().len(), 3);
    assert_eq!(
        renewed["untouched_allowances"][0]["grantee"],
        json!(bob.to_string())
    );

    let request = json!({"grantee": bob.to_string()});
    let plan = flow
        .call(options(
            "grant.query.revoke",
            request.clone(),
            Some("alice"),
        ))
        .await
        .unwrap();
    flow.call(options("grant.command.revoke", request, Some("alice")))
        .await
        .unwrap();

    let messages: Vec<&Value> = plan["grants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|grant| &grant["message"])
        .collect();
    assert_eq!(messages, [&json!(CREATE_SERVICE), &json!(SEND)]);
    assert_eq!(
        plan["not_revocable"][0]["authorization"],
        json!(STAKE_AUTHORIZATION)
    );
    assert_eq!(plan["not_revocable"][0]["message"], Value::Null);
    let left = flow
        .call(options(
            "grant.query.list",
            json!({"grantee": bob.to_string()}),
            None,
        ))
        .await
        .unwrap();
    assert_eq!(left["grants"].as_array().unwrap().len(), 1);
    assert_eq!(
        left["grants"][0]["authorization"],
        json!(STAKE_AUTHORIZATION)
    );
    assert_eq!(left["allowances"], json!([]));
}
