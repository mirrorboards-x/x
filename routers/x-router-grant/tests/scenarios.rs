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
//! - `grant create` gives a key whose scope holds `MsgHostingExec` one `HostingExecAuthorization`
//!   with exactly the scope's inner types and `--budget-subject` (an identity or a service of
//!   the organization, the root without it) and a `GenericAuthorization` for each other type,
//!   never a `GenericAuthorization` on `MsgHostingExec`; `--budget-subject` is refused for a key
//!   without `MsgHostingExec`, for a subject that does not read, does not exist or is another
//!   organization's; `grant renew` carries the authorization with its list and subject, or with
//!   the subject `--budget-subject` names; `grant list` shows both; `grant revoke` revokes it;
//! - `grant renew` touches only the delegations x gives and lists the rest as untouched, and
//!   `grant revoke` revokes a grant by the type of messages it allows, never by its
//!   authorization's type, and leaves one whose type x cannot derive;
//! - a tranche-key, a delegated key whose types are exactly `MsgDrawBudget` and
//!   `MsgSettleTranche` (aura-spec MS-92), gets its two grants and one periodic allowance with the
//!   same term, in `grant create`, in `grant renew`, which builds it again without what the chain
//!   set in it, and in the replacement of the active key; any other delegated key keeps the basic
//!   allowance.

use std::rc::Rc;
use std::time::Duration;

use aura_chain_sdk::aura::escrow::v1::DepositAuthorization;
use aura_chain_sdk::aura::service::v1::MsgCreateService;
use aura_chain_sdk::cosmos::bank::v1beta1::SendAuthorization;
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use aura_chain_sdk::cosmos::feegrant::v1beta1::{
    AllowedMsgAllowance, BasicAllowance, PeriodicAllowance,
};
use serde_json::{Value, json};
use x_core::network::LOCALNET;
use x_core::{
    CallContext, CallContextOptions, Cancellation, Delegation, Failure, KeyLabel, NamedKey, Network,
};
use x_flow::{CallFlow, CallOptions, Consent, PersonAtHost, example_calls, run_example};
use x_ports::chain::TxMessage;
use x_ports::chain::grants::{AllowanceOnChain, exec_type_url};
use x_ports::clock::{Clock as _, UnixTime};
use x_ports::port_set::{CallBinding, PortSet, SimplePorts};
use x_ports_substitute::signer::substitute_public_key;
use x_ports_substitute::{ExampleWorld, SubstituteSigner};
use x_router_grant::XGrantRouter;
use x_scenario::scenario;

const CREATE_SERVICE: &str = "/aura.service.v1.MsgCreateService";
const SEND: &str = "/cosmos.bank.v1beta1.MsgSend";

/// The deposits of the escrow module, which a `DepositAuthorization` allows.
const DEPOSIT: &str = "/aura.escrow.v1.MsgAccountDeposit";

/// An authorization x cannot read: the staking module's, which `aura-chain-sdk` does not have.
const STAKE_AUTHORIZATION: &str = "/cosmos.staking.v1beta1.StakeAuthorization";

/// The delegated key of the scenarios, of `acme`, which no grant names yet.
const DEPLOY: &str = "deploy";

/// The delegated key of `acme` whose scope holds `MsgHostingExec`, which no grant names yet.
const HOSTING: &str = "hosting";

const HOSTING_EXEC: &str = "/aura.identity.v1.MsgHostingExec";
const HOSTING_AUTHORIZATION: &str = "/aura.identity.v1.HostingExecAuthorization";

/// The inner types of `hosting`'s `MsgHostingExec`, in ascending order.
const HOSTED: [&str; 2] = [
    "/aura.deployment.v1beta4.MsgCloseDeployment",
    "/aura.market.v1beta5.MsgCreateLease",
];

/// The term of the scenarios' grants, after the steered clock's start.
const TERM: &str = "2027-01-10T00:00:00Z";

const DRAW_BUDGET: &str = "/aura.budget.v1.MsgDrawBudget";
const SETTLE_TRANCHE: &str = "/aura.budget.v1.MsgSettleTranche";

/// The delegated key of `acme` whose types are exactly the tranche-key's, which no grant names yet.
const GATEWAY: &str = "gateway";

/// A delegated key of `acme` with one of the two tranche types, and one with both and another.
const DRAW_ONLY: &str = "draw-only";
const GATEWAY_AND_MORE: &str = "gateway-and-more";

/// The signer of the world with the delegated keys of `acme`: `release`, the world's, which may
/// create services, `deploy`, which may create services and send coins, and `idle`, whose scope
/// holds nothing; and `outsider`, a delegated key of `globex`.
fn signer_with_deploy() -> SubstituteSigner {
    let of = |identity: &str, messages: &[&str]| Delegation {
        identity: identity.to_owned(),
        messages: messages
            .iter()
            .map(|message| (*message).to_owned())
            .collect(),
        hosting_exec_messages: Vec::new(),
    };

    SubstituteSigner::with_keys(&["alice", "bob"])
        .delegating(ExampleWorld::DELEGATED_KEY, of("acme", &[CREATE_SERVICE]))
        .delegating(DEPLOY, of("acme", &[CREATE_SERVICE, SEND]))
        .delegating("idle", of("acme", &[]))
        .delegating(GATEWAY, of("acme", &[SETTLE_TRANCHE, DRAW_BUDGET]))
        .delegating(DRAW_ONLY, of("acme", &[DRAW_BUDGET]))
        .delegating(
            GATEWAY_AND_MORE,
            of("acme", &[DRAW_BUDGET, SETTLE_TRANCHE, CREATE_SERVICE]),
        )
        .delegating(
            HOSTING,
            Delegation {
                identity: "acme".to_owned(),
                messages: vec![CREATE_SERVICE.to_owned(), HOSTING_EXEC.to_owned()],
                hosting_exec_messages: HOSTED.iter().map(|inner| (*inner).to_owned()).collect(),
            },
        )
        .delegating("outsider", of("globex", &[CREATE_SERVICE]))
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
                hosting_exec_messages: Vec::new(),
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

        run_example(&flow, &example, ExampleWorld::NETWORK, ExampleWorld::KEY)
            .await
            .unwrap();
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
            "allowance": "/cosmos.feegrant.v1beta1.AllowedMsgAllowance",
            "spend_limit": "2000000uakt",
            "expiration": {"kind": "until_revoked"},
            "allowed_messages": [exec_type_url()],
            "period_seconds": null,
            "period_spend_limit": null,
            "period_can_spend": null,
            "period_reset": null,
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
        (DEPLOY, with(json!({})), "acting_key_delegated"),
        (
            "alice",
            with(json!({"grantee": address("outsider")})),
            "grantee_not_delegated",
        ),
        (
            "alice",
            with(json!({"grantee": address("idle")})),
            "grantee_not_delegated",
        ),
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

/// An allowance of the pair with an expiration keeps it queued in `x/feegrant` v0.2.0 through a
/// revocation, also once the time has passed, until an end-of-block cleanup takes it, so
/// `grant create` and `grant renew` refuse to grant it again whenever the chain shows it, whether
/// its expiration is to come or passed. Once a block's cleanup removed it, the allowance granted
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
    let create_again = create.clone();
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

    // A block's cleanup takes at most 200 expirations, the earliest first: with 200 of others
    // before it, the pair's allowance outlives its expiration on the chain for a block.
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let start = world.node.block_time().seconds;
    let mallory = substitute_public_key("mallory").address();
    for index in 0..200 {
        let other = substitute_public_key(&format!("other-{index}")).address();
        world.node.set_allowance(
            &mallory,
            &other,
            &[("uakt", 1)],
            Some(UnixTime {
                seconds: start + 10,
                nanoseconds: 0,
            }),
            &[],
        );
    }
    let passed = UnixTime {
        seconds: start + 20,
        nanoseconds: 0,
    };
    world
        .node
        .set_allowance(&alice, &deploy, &[("uakt", 1_000)], Some(passed), &[]);
    world.node.commit_block_at(UnixTime {
        seconds: start + 30,
        nanoseconds: 0,
    });
    assert!(
        listed(&flow).await["allowances"]
            .as_array()
            .unwrap()
            .iter()
            .any(|allowance| allowance["grantee"] == json!(deploy.to_string())),
        "the chain still shows the pair's allowance after its expiration"
    );
    let refused = flow
        .call(options("grant.command.create", create_again, Some("alice")))
        .await
        .unwrap_err();
    assert_eq!(
        refused.code, "allowance_expiry_pending",
        "{}",
        refused.message
    );
    assert_eq!(broadcasts(&world), 0);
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

    let bob = substitute_public_key("bob").address();
    world.aura.add_identity("bob-team", &bob, &bob);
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

/// `grant renew` touches only the delegations of the acting key's identity: the
/// `GenericAuthorization` grants of types of the scope of a delegated key of `acme` on the
/// signer's list of keys, and the pair's allowance. `bob`, no delegated key, keeps its
/// `GenericAuthorization`, `SendAuthorization`, `DepositAuthorization`, staking authorization and
/// allowance from `alice`, and `release` its grant of a type outside its scope, all listed as
/// untouched. `grant revoke` of `bob` revokes the `GenericAuthorization` by its message, the
/// `SendAuthorization` by `MsgSend` and the `DepositAuthorization` by `MsgAccountDeposit`, never by
/// the authorization's own type, revokes the allowance, and leaves the staking authorization,
/// whose messages x cannot derive, listed as not revocable.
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
    world.node.set_authorization(
        &alice,
        &bob,
        DEPOSIT,
        TxMessage::of(&DepositAuthorization::default())
            .as_any()
            .clone(),
    );
    world
        .node
        .set_allowance(&alice, &bob, &[("uakt", 1_000)], None, &[]);
    let release = substitute_public_key(ExampleWorld::DELEGATED_KEY).address();
    world.node.set_grant(&alice, &release, SEND, None);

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
    assert_eq!(renewed["grants"][0]["message"], json!(CREATE_SERVICE));
    let untouched = renewed["untouched_grants"].as_array().unwrap();
    assert_eq!(untouched.len(), 5, "{untouched:?}");
    assert!(
        untouched
            .iter()
            .any(|grant| grant["grantee"] == json!(release.to_string())
                && grant["message"] == json!(SEND)),
        "a grant of a type outside release's scope stays: {untouched:?}"
    );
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
    assert_eq!(
        messages,
        [&json!(CREATE_SERVICE), &json!(SEND), &json!(DEPOSIT)]
    );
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

/// `grant renew` and `grant revoke` refuse what does not check before anything is signed: no
/// address, a spend limit outside the fee denomination, a past term, a key that is the active key
/// of no identity, and a delegated key acting.
#[scenario]
async fn renew_and_revoke_refuse_what_does_not_check() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let cases = [
        (
            "grant.command.renew",
            "alice",
            json!({"spend_limit": "1uakt", "grantee": "x"}),
            "address_invalid",
        ),
        (
            "grant.command.renew",
            "alice",
            json!({"spend_limit": "1uatom"}),
            "spend_limit_invalid",
        ),
        (
            "grant.command.renew",
            "alice",
            json!({"spend_limit": "1uakt", "expires": "2026-12-01T00:00:00Z"}),
            "expires_invalid",
        ),
        (
            "grant.command.renew",
            "bob",
            json!({"spend_limit": "1uakt"}),
            "not_active_key",
        ),
        (
            "grant.command.renew",
            DEPLOY,
            json!({"spend_limit": "1uakt"}),
            "acting_key_delegated",
        ),
        (
            "grant.command.revoke",
            DEPLOY,
            json!({"grantee": address("release")}),
            "acting_key_delegated",
        ),
    ];

    for (operation, key, request, code) in cases {
        let refused = flow
            .call(options(operation, request.clone(), Some(key)))
            .await
            .unwrap_err();

        assert_eq!(
            refused.code, code,
            "{operation} {request}: {}",
            refused.message
        );
    }
    assert_eq!(broadcasts(&world), 0);
}

/// An allowance of a shape x does not read, an `AllowedMsgAllowance` inside another, breaks
/// nothing: from an outsider to `deploy` it neither stops `grant create` of `alice`, which reads
/// its own pair alone, nor `grant list`, which shows it as of an unknown kind; from `alice` itself
/// `grant create` refuses to grant over it with `allowance_unreadable`.
#[scenario]
async fn an_allowance_of_a_shape_x_does_not_read_breaks_neither_create_nor_list() {
    let nested = || {
        let inner = TxMessage::of(&AllowedMsgAllowance {
            allowance: None,
            allowed_messages: vec![exec_type_url()],
        })
        .as_any()
        .clone();
        TxMessage::of(&AllowedMsgAllowance {
            allowance: Some(inner),
            allowed_messages: vec![exec_type_url()],
        })
        .as_any()
        .clone()
    };
    let deploy = substitute_public_key(DEPLOY).address();
    let create = json!({"grantee": deploy.to_string(), "spend_limit": "1000uakt"});

    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let outsider = substitute_public_key("mallory").address();
    world
        .node
        .set_foreign_allowance(&outsider, &deploy, nested());
    flow.call(options(
        "grant.command.create",
        create.clone(),
        Some("alice"),
    ))
    .await
    .unwrap();
    let listed = flow
        .call(options(
            "grant.query.list",
            json!({"grantee": deploy.to_string()}),
            None,
        ))
        .await
        .unwrap();
    let foreign = listed["allowances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|allowance| allowance["granter"] == json!(outsider.to_string()))
        .unwrap()
        .clone();
    assert_eq!(foreign["expiration"], json!({"kind": "unknown"}));
    assert_eq!(foreign["spend_limit"], Value::Null);

    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let alice = substitute_public_key("alice").address();
    world.node.set_foreign_allowance(&alice, &deploy, nested());
    let refused = flow
        .call(options("grant.command.create", create, Some("alice")))
        .await
        .unwrap_err();
    assert_eq!(refused.code, "allowance_unreadable", "{}", refused.message);
    assert_eq!(broadcasts(&world), 0);
}

/// The plan of `grant revoke` warns of an allowance with an expiration: the chain keeps it queued
/// after the revocation, and an allowance granted to the pair before it is taken would go.
#[scenario]
async fn a_revocation_of_an_allowance_with_an_expiration_warns_of_the_queue() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let alice = substitute_public_key("alice").address();
    let deploy = substitute_public_key(DEPLOY).address();
    let ends = UnixTime {
        seconds: world.node.block_time().seconds + 3_600,
        nanoseconds: 0,
    };
    world.node.set_allowance(
        &alice,
        &deploy,
        &[("uakt", 1_000)],
        Some(ends),
        &[exec_type_url()],
    );

    let plan = flow
        .call(options(
            "grant.query.revoke",
            json!({"grantee": deploy.to_string()}),
            Some("alice"),
        ))
        .await
        .unwrap();

    assert!(
        plan["plan"]["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|step| {
                let step = step.as_str().unwrap();
                step.contains("keeps queued") && step.contains(&ends.to_string())
            }),
        "{plan}"
    );
}

/// The grants of `alice` to `grantee`, as `grant list` gives them.
async fn grants_to(flow: &CallFlow, grantee: &str) -> Vec<Value> {
    listed(flow).await["grants"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|grant| grant["grantee"] == json!(address(grantee)))
        .cloned()
        .collect()
}

/// The grant of `MsgHostingExec` among `grants`.
fn hosting_grant(grants: &[Value]) -> &Value {
    grants
        .iter()
        .find(|grant| grant["message"] == json!(HOSTING_EXEC))
        .unwrap_or_else(|| panic!("no grant of MsgHostingExec: {grants:?}"))
}

/// `grant create` for a key whose scope holds `MsgHostingExec` (X-30, ID-80): one
/// `HostingExecAuthorization` whose list is exactly the scope's inner types, with the budget
/// subject `--budget-subject` names, an identity or a service address, or none for the
/// organization's root, and a `GenericAuthorization` for each other type; never a
/// `GenericAuthorization` on `MsgHostingExec`.
#[scenario]
async fn a_grant_for_a_hosting_exec_scope_is_one_hosting_exec_authorization_with_the_list_and_subject()
 {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let acme = world.aura.identity("acme").unwrap().id;
    let service = 1;
    let create = |extra: Value| {
        let mut request = json!({"grantee": address(HOSTING), "spend_limit": "1000000uakt"});
        request
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        request
    };

    let plan = flow
        .call(options(
            "grant.query.create",
            create(json!({})),
            Some("alice"),
        ))
        .await
        .unwrap();
    assert_eq!(plan["hosting_exec_messages"], json!(HOSTED));
    assert_eq!(plan["budget_subject"], Value::Null);
    assert!(
        plan["plan"]["steps"]
            .to_string()
            .contains("the organization's root"),
        "{}",
        plan["plan"]
    );
    assert_eq!(broadcasts(&world), 0);

    flow.call(options(
        "grant.command.create",
        create(json!({})),
        Some("alice"),
    ))
    .await
    .unwrap();
    assert_eq!(broadcasts(&world), 1);
    let grants = grants_to(&flow, HOSTING).await;
    assert_eq!(grants.len(), 2, "{grants:?}");
    let hosting = hosting_grant(&grants);
    assert_eq!(hosting["authorization"], json!(HOSTING_AUTHORIZATION));
    assert_eq!(hosting["hosting_exec_messages"], json!(HOSTED));
    assert_eq!(hosting["budget_subject"], Value::Null);
    let generic = grants
        .iter()
        .find(|grant| grant["message"] == json!(CREATE_SERVICE))
        .unwrap();
    assert_eq!(
        (
            &generic["authorization"],
            &generic["hosting_exec_messages"],
            &generic["budget_subject"]
        ),
        (
            &json!("/cosmos.authz.v1beta1.GenericAuthorization"),
            &json!([]),
            &Value::Null
        )
    );

    for (subject, expected) in [
        (
            "acme:public",
            json!({"kind": "service", "id": service.to_string()}),
        ),
        ("acme", json!({"kind": "identity", "id": acme.to_string()})),
    ] {
        let request = create(json!({"budget_subject": subject}));
        let plan = flow
            .call(options(
                "grant.query.create",
                request.clone(),
                Some("alice"),
            ))
            .await
            .unwrap();
        assert_eq!(plan["budget_subject"], expected, "{subject}");
        assert!(
            plan["plan"]["steps"].to_string().contains(subject),
            "{}",
            plan["plan"]
        );
        flow.call(options("grant.command.create", request, Some("alice")))
            .await
            .unwrap();
        let grants = grants_to(&flow, HOSTING).await;
        assert_eq!(grants.len(), 2, "overwritten, not added: {grants:?}");
        assert_eq!(
            hosting_grant(&grants)["budget_subject"],
            expected,
            "{subject}"
        );
        assert_eq!(
            hosting_grant(&grants)["hosting_exec_messages"],
            json!(HOSTED)
        );
    }
}

/// `--budget-subject` is for a key whose scope holds `MsgHostingExec`, and names an identity or a
/// service address of the organization that exists; every other is refused before anything is
/// signed.
#[scenario]
async fn a_budget_subject_that_does_not_apply_or_check_is_refused_before_anything_is_signed() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let cases = [
        (DEPLOY, "acme", "budget_subject_without_hosting_exec"),
        (HOSTING, "", "budget_subject_invalid"),
        (HOSTING, "acme:", "budget_subject_invalid"),
        (HOSTING, "acme:public:more", "budget_subject_invalid"),
        (HOSTING, "Not A Name", "budget_subject_invalid"),
        (HOSTING, "ac", "budget_subject_invalid"),
        (HOSTING, "acme/ci/deep", "budget_subject_invalid"),
        (HOSTING, "acme/a--b", "budget_subject_invalid"),
        (HOSTING, "acme/-ci", "budget_subject_invalid"),
        (HOSTING, "acme/ci-", "budget_subject_invalid"),
        (HOSTING, "acme/9ci", "budget_subject_invalid"),
        (HOSTING, "acme:Api", "budget_subject_invalid"),
        (HOSTING, "acme:api-", "budget_subject_invalid"),
        (HOSTING, "acme:a/b", "budget_subject_invalid"),
        (HOSTING, "acme:missing", "budget_subject_not_found"),
        (HOSTING, "acme/nobody-here", "budget_subject_not_found"),
        (
            HOSTING,
            "nobody-here",
            "budget_subject_outside_organization",
        ),
        (HOSTING, "globex", "budget_subject_outside_organization"),
        (
            HOSTING,
            "globex:anything",
            "budget_subject_outside_organization",
        ),
    ];

    for (grantee, subject, code) in cases {
        for operation in ["grant.query.create", "grant.command.create"] {
            let refused = flow
                .call(options(
                    operation,
                    json!({
                        "grantee": address(grantee),
                        "spend_limit": "1uakt",
                        "budget_subject": subject,
                    }),
                    Some("alice"),
                ))
                .await
                .unwrap_err();

            assert_eq!(refused.code, code, "{operation} {grantee} {subject:?}");
        }
    }
    assert_eq!(broadcasts(&world), 0);
}

/// `grant renew` grants the `HostingExecAuthorization` of a delegation again with the new term, its
/// list and its budget subject as the chain holds them, or with the subject `--budget-subject`
/// names; `--budget-subject` is refused when no delegation it renews holds one.
#[scenario]
async fn a_renewal_carries_the_hosting_exec_authorization_with_its_list_and_subject() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let acme = world.aura.identity("acme").unwrap().id;
    let renew = |extra: Value| {
        let mut request = json!({"spend_limit": "2000000uakt", "grantee": address(HOSTING)});
        request
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        flow.call(options("grant.command.renew", request, Some("alice")))
    };
    flow.call(options(
        "grant.command.create",
        json!({
            "grantee": address(HOSTING),
            "spend_limit": "1000000uakt",
            "budget_subject": "acme:public",
        }),
        Some("alice"),
    ))
    .await
    .unwrap();
    let service = json!({"kind": "service", "id": "1"});

    let renewed = renew(json!({"expires": TERM})).await.unwrap();
    assert_eq!(broadcasts(&world), 2);
    let grants = grants_to(&flow, HOSTING).await;
    assert_eq!(grants.len(), 2);
    let hosting = hosting_grant(&grants);
    assert_eq!(hosting["authorization"], json!(HOSTING_AUTHORIZATION));
    assert_eq!(hosting["hosting_exec_messages"], json!(HOSTED));
    assert_eq!(hosting["budget_subject"], service);
    assert_eq!(
        hosting["expiration"],
        json!({"kind": "at", "time": "2027-01-10T00:00:00.000000000Z"})
    );
    assert!(
        renewed["grants"].as_array().unwrap().iter().any(|grant| {
            grant["message"] == json!(HOSTING_EXEC) && grant["budget_subject"] == service
        }),
        "{renewed}"
    );

    renew(json!({"budget_subject": "acme"})).await.unwrap();
    let grants = grants_to(&flow, HOSTING).await;
    assert_eq!(
        hosting_grant(&grants)["budget_subject"],
        json!({"kind": "identity", "id": acme.to_string()})
    );
    assert_eq!(
        hosting_grant(&grants)["hosting_exec_messages"],
        json!(HOSTED)
    );
    assert_eq!(
        hosting_grant(&grants)["expiration"],
        json!({"kind": "until_revoked"})
    );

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
    let before = broadcasts(&world);
    let refused = flow
        .call(options(
            "grant.command.renew",
            json!({
                "spend_limit": "2000000uakt",
                "grantee": deploy.to_string(),
                "budget_subject": "acme",
            }),
            Some("alice"),
        ))
        .await
        .unwrap_err();
    assert_eq!(refused.code, "budget_subject_without_hosting_exec");
    assert_eq!(broadcasts(&world), before);
}

/// `grant revoke` revokes the `HostingExecAuthorization` by the type it allows, `MsgHostingExec`.
#[scenario]
async fn a_revocation_revokes_a_hosting_exec_authorization_by_its_message() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    flow.call(options(
        "grant.command.create",
        json!({"grantee": address(HOSTING), "spend_limit": "1000000uakt"}),
        Some("alice"),
    ))
    .await
    .unwrap();

    let revoked = flow
        .call(options(
            "grant.command.revoke",
            json!({"grantee": address(HOSTING)}),
            Some("alice"),
        ))
        .await
        .unwrap();

    assert_eq!(revoked["messages"], json!([CREATE_SERVICE, HOSTING_EXEC]));
    assert!(grants_to(&flow, HOSTING).await.is_empty());
}

/// A budget subject is an identity or a service that exists: an identity the chain keeps as a
/// tombstone (`DELETED`) is `budget_subject_not_found`, for `grant create` and, when it is the
/// subject a grant keeps, for `grant renew`; the plan of a renewal names the subject it keeps by
/// its name, `acme/ci` or `acme:public`, not by its identifier; a kept subject of another
/// organization is `budget_subject_outside_organization`, which only a renewal can meet.
#[scenario]
async fn a_deleted_or_foreign_subject_is_refused_and_a_kept_one_is_named_in_the_plan() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let bob = substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/ci", "acme", &bob);
    let create = |subject: &str| {
        flow.call(options(
            "grant.command.create",
            json!({"grantee": address(HOSTING), "spend_limit": "1000000uakt",
                   "budget_subject": subject}),
            Some("alice"),
        ))
    };
    let renew_plan = |extra: Value| {
        let mut request = json!({"spend_limit": "2000000uakt", "grantee": address(HOSTING)});
        request
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        flow.call(options("grant.query.renew", request, Some("alice")))
    };

    create("acme/ci").await.unwrap();
    let plan = renew_plan(json!({})).await.unwrap();
    let steps = plan["plan"]["steps"].to_string();
    assert!(steps.contains("the budget of acme/ci"), "{steps}");
    create("acme:public").await.unwrap();
    let plan = renew_plan(json!({})).await.unwrap();
    let steps = plan["plan"]["steps"].to_string();
    assert!(steps.contains("the budget of acme:public"), "{steps}");

    create("acme/ci").await.unwrap();
    world.aura.add_service("acme/ci", "api", "xmcp", &[7; 32]);
    create("acme/ci:api").await.unwrap();
    world.aura.delete_identity("acme/ci");
    let refused = create("acme/ci:api").await.unwrap_err();
    assert_eq!(
        refused.code, "budget_subject_not_found",
        "a service of a deleted identity: {}",
        refused.message
    );
    let refused = create("acme/ci").await.unwrap_err();
    assert_eq!(
        refused.code, "budget_subject_not_found",
        "{}",
        refused.message
    );
    let refused = renew_plan(json!({})).await.unwrap_err();
    assert_eq!(
        refused.code, "budget_subject_not_found",
        "{}",
        refused.message
    );
    assert!(
        refused.message.contains("--budget-subject") && refused.message.contains("--grantee"),
        "a hint for the way out: {}",
        refused.message
    );
    renew_plan(json!({"budget_subject": "acme"})).await.unwrap();

    let alice = substitute_public_key("alice").address();
    let hosting = substitute_public_key(HOSTING).address();
    let globex = world.aura.identity("globex").unwrap().id;
    world.node.set_authorization(
        &alice,
        &hosting,
        HOSTING_EXEC,
        x_ports::chain::grants::hosting_exec_grant(
            &alice,
            &alice,
            &HOSTED.map(str::to_owned),
            Some(aura_chain_sdk::aura::budget::v1::Subject {
                kind: aura_chain_sdk::aura::budget::v1::SubjectKind::Identity as i32,
                id: globex,
            }),
            None,
        )
        .grant
        .and_then(|grant| grant.authorization)
        .expect("a grant has an authorization"),
    );
    let refused = renew_plan(json!({})).await.unwrap_err();
    assert_eq!(
        refused.code, "budget_subject_outside_organization",
        "{}",
        refused.message
    );
}

/// `grant renew` keeps a strict subset of the key's inner types as it is, and leaves alone a
/// `HostingExecAuthorization` whose list holds a type off the key's list and a
/// `GenericAuthorization` on `MsgHostingExec`, which x never grants: both stay as they are, listed
/// as untouched.
#[scenario]
async fn renew_keeps_a_subset_and_leaves_a_wider_list_and_a_generic_hosting_exec_alone() {
    let world = ExampleWorld::new();
    let flow = flow_on(&world);
    let alice = substitute_public_key("alice").address();
    let hosting = substitute_public_key(HOSTING).address();
    let signer_list =
        |types: &[&str]| -> Vec<String> { types.iter().map(|inner| (*inner).to_owned()).collect() };
    let authorization_of = |types: &[&str]| {
        x_ports::chain::grants::hosting_exec_grant(&alice, &alice, &signer_list(types), None, None)
            .grant
            .and_then(|grant| grant.authorization)
            .unwrap()
    };
    let renew = || {
        flow.call(options(
            "grant.command.renew",
            json!({"spend_limit": "2000000uakt", "grantee": address(HOSTING), "expires": TERM}),
            Some("alice"),
        ))
    };
    world.node.set_allowance(
        &alice,
        &hosting,
        &[("uakt", 1_000_000)],
        None,
        &[exec_type_url()],
    );

    world.node.set_authorization(
        &alice,
        &hosting,
        HOSTING_EXEC,
        authorization_of(&[HOSTED[0]]),
    );
    renew().await.unwrap();
    let grants = grants_to(&flow, HOSTING).await;
    assert_eq!(
        hosting_grant(&grants)["hosting_exec_messages"],
        json!([HOSTED[0]])
    );
    assert_eq!(
        hosting_grant(&grants)["expiration"],
        json!({"kind": "at", "time": "2027-01-10T00:00:00.000000000Z"})
    );

    let wider = [HOSTED[0], HOSTED[1], "/cosmos.bank.v1beta1.MsgSend"];
    world
        .node
        .set_authorization(&alice, &hosting, HOSTING_EXEC, authorization_of(&wider));
    let renewed = renew().await.unwrap();
    assert_eq!(
        renewed["grants"],
        json!([]),
        "a wider list is no delegation x renews"
    );
    let listed = grants_to(&flow, HOSTING).await;
    assert_eq!(
        hosting_grant(&listed)["hosting_exec_messages"],
        json!(wider)
    );
    assert_eq!(
        hosting_grant(&listed)["expiration"],
        json!({"kind": "until_revoked"})
    );

    world.node.set_grant(&alice, &hosting, HOSTING_EXEC, None);
    let plan = flow
        .call(options(
            "grant.query.renew",
            json!({"spend_limit": "2000000uakt", "grantee": address(HOSTING)}),
            Some("alice"),
        ))
        .await
        .unwrap();
    assert_eq!(plan["grants"], json!([]));
    assert!(
        plan["untouched_grants"].to_string().contains(HOSTING_EXEC),
        "{plan}"
    );
    renew().await.unwrap();
    let listed = grants_to(&flow, HOSTING).await;
    assert_eq!(
        hosting_grant(&listed)["authorization"],
        json!("/cosmos.authz.v1beta1.GenericAuthorization")
    );
}

/// A world whose node knows the two messages of a tranche-key: the budget module is no part of the
/// substitute, and `x/authz` refuses a grant of a message the node does not know as `invalid
/// type`, which the chain does not for these.
fn tranche_world() -> ExampleWorld {
    use aura_chain_sdk::aura::budget::v1::{
        MsgDrawBudget, MsgDrawBudgetResponse, MsgSettleTranche, MsgSettleTrancheResponse,
    };

    let world = ExampleWorld::new();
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

    world
}

/// The allowance the vault takes for a tranche-key (xvault-spec XV-60, aura-spec MS-92):
/// `AllowedMsgAllowance` for `MsgExec` alone over a `PeriodicAllowance` of 24 hours and 32000000
/// uakt a period, with no total limit, the term of the grants or none (the vault requires one end
/// for a tranche-key) and nothing the chain keeps in it (`period_can_spend`, `period_reset`).
fn tranche_allowance(expires: Option<&str>) -> TxMessage {
    let periodic: PeriodicAllowance = serde_json::from_value(json!({
        "basic": expires.map_or_else(|| json!({}), |time| json!({"expiration": time})),
        "period": "86400s",
        "periodSpendLimit": [{"denom": "uakt", "amount": "32000000"}],
    }))
    .unwrap();
    let inner = TxMessage::of(&periodic).as_any().clone();

    TxMessage::of(&AllowedMsgAllowance {
        allowance: Some(inner),
        allowed_messages: vec![exec_type_url()],
    })
}

/// An allowance of the shape the chain holds after it paid a tranche-key's fee: the period's
/// `period_can_spend` and `period_reset` set by the chain, and a total limit nobody gave it.
fn tranche_allowance_as_the_chain_left_it(expires: Option<&str>) -> TxMessage {
    let spend_limit = json!([{"denom": "uakt", "amount": "7000000"}]);
    let basic = match expires {
        Some(time) => json!({"spendLimit": spend_limit, "expiration": time}),
        None => json!({"spendLimit": spend_limit}),
    };
    let periodic: PeriodicAllowance = serde_json::from_value(json!({
        "basic": basic,
        "period": "86400s",
        "periodSpendLimit": [{"denom": "uakt", "amount": "32000000"}],
        "periodCanSpend": [{"denom": "uakt", "amount": "31000000"}],
        "periodReset": "2027-01-02T00:00:00Z",
    }))
    .unwrap();
    let inner = TxMessage::of(&periodic).as_any().clone();

    TxMessage::of(&AllowedMsgAllowance {
        allowance: Some(inner),
        allowed_messages: vec![exec_type_url()],
    })
}

/// The basic allowance of every other delegated key (X-30): `MsgExec` alone over a
/// `BasicAllowance` of `limit` uakt without a term.
fn basic_allowance(limit: &str) -> TxMessage {
    let basic = BasicAllowance {
        spend_limit: vec![ChainCoin {
            denom: "uakt".to_owned(),
            amount: limit.to_owned(),
        }],
        expiration: None,
    };
    let inner = TxMessage::of(&basic).as_any().clone();

    TxMessage::of(&AllowedMsgAllowance {
        allowance: Some(inner),
        allowed_messages: vec![exec_type_url()],
    })
}

/// The allowance `alice` gives `grantee` on the chain, as the chain holds it.
async fn allowance_of(world: &ExampleWorld, grantee: &str) -> AllowanceOnChain {
    let port_set = PortSet::new(simple_ports(world));
    let (ports, _life) = port_set.for_call(CallBinding {
        network: Network::built_in(LOCALNET),
        context: Rc::new(CallContext::new(CallContextOptions {
            acting_key: None,
            named_keys: Vec::new(),
            cancellation: Cancellation::new(),
        })),
    });

    ports
        .chain
        .reading()
        .allowance_of_pair(
            &substitute_public_key("alice").address(),
            &substitute_public_key(grantee).address(),
        )
        .await
        .unwrap()
        .expect("the pair holds an allowance")
}

/// `grant create` for a tranche-key, whose types are exactly `MsgDrawBudget` and
/// `MsgSettleTranche` whatever the order, in one transaction: the two grants and one
/// `MsgGrantAllowance` of the periodic allowance of MS-92, which the vault takes. The allowance
/// ends with the grants: it has their term, or none when they have none. The plan shows the period
/// and no total limit.
#[scenario]
async fn a_tranche_key_gets_two_grants_and_one_periodic_allowance_with_the_same_term() {
    for expires in [Some(TERM), None] {
        let world = tranche_world();
        let flow = flow_on(&world);
        let mut request = json!({"grantee": address(GATEWAY)});
        if let Some(term) = expires {
            request["expires"] = json!(term);
        }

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
        assert_eq!(created["messages"], json!([SETTLE_TRANCHE, DRAW_BUDGET]));
        assert_eq!(plan["spend_limit"], Value::Null);
        assert_eq!(plan["period_seconds"], json!(86400));
        assert_eq!(plan["period_spend_limit"], json!("32000000uakt"));
        let gateway = address(GATEWAY);
        let list = listed(&flow).await;
        let grants: Vec<&Value> = list["grants"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|grant| grant["grantee"] == json!(gateway))
            .collect();
        assert_eq!(grants.len(), 2, "{list}");
        let term = expires.map_or_else(
            || json!({"kind": "until_revoked"}),
            |_| json!({"kind": "at", "time": "2027-01-10T00:00:00.000000000Z"}),
        );
        assert!(grants.iter().all(|grant| grant["expiration"] == term));
        let mut types: Vec<&str> = grants
            .iter()
            .map(|grant| grant["message"].as_str().unwrap())
            .collect();
        types.sort_unstable();
        assert_eq!(types, [DRAW_BUDGET, SETTLE_TRANCHE]);
        let allowances: Vec<&Value> = list["allowances"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|allowance| allowance["grantee"] == json!(gateway))
            .collect();
        assert_eq!(allowances.len(), 1, "{list}");
        assert_eq!(allowances[0]["expiration"], term);

        assert_eq!(
            allowance_of(&world, GATEWAY).await.allowance,
            *tranche_allowance(expires).as_any()
        );
    }
}

/// Only the exact set of two types is a tranche-key: a delegated key with one of them, or with
/// both and another type, keeps the basic allowance of its limit without a term.
#[scenario]
async fn a_key_whose_types_are_not_exactly_the_tranche_types_keeps_the_basic_allowance() {
    for key in [DRAW_ONLY, GATEWAY_AND_MORE] {
        let world = tranche_world();
        let flow = flow_on(&world);
        let request =
            json!({"grantee": address(key), "spend_limit": "2000000uakt", "expires": TERM});

        let plan = flow
            .call(options(
                "grant.query.create",
                request.clone(),
                Some("alice"),
            ))
            .await
            .unwrap();
        flow.call(options("grant.command.create", request, Some("alice")))
            .await
            .unwrap();

        assert_eq!(plan["spend_limit"], json!("2000000uakt"), "{key}");
        assert_eq!(
            allowance_of(&world, key).await.allowance,
            *basic_allowance("2000000").as_any(),
            "{key}"
        );
    }
}

/// `grant renew` builds a tranche-key's periodic allowance again from nothing: no total limit,
/// no `period_can_spend` and no `period_reset` the chain set, and the new term of the grants or
/// none; a tranche-key that holds no allowance gets it. An allowance that holds a term is
/// `allowance_expiry_pending` as for any key, until a step of its own removes that guard.
#[scenario]
async fn a_renewal_builds_a_tranche_key_s_periodic_allowance_again_without_what_the_chain_set() {
    let alice = substitute_public_key("alice").address();
    let gateway = substitute_public_key(GATEWAY).address();
    let request = |expires: Option<&str>| {
        let mut request = json!({"grantee": gateway.to_string()});
        if let Some(term) = expires {
            request["expires"] = json!(term);
        }
        request
    };
    let give_the_grants = |world: &ExampleWorld| {
        world.node.set_grant(&alice, &gateway, DRAW_BUDGET, None);
        world.node.set_grant(&alice, &gateway, SETTLE_TRANCHE, None);
    };

    for expires in [Some(TERM), None] {
        for held in [true, false] {
            let world = tranche_world();
            let flow = flow_on(&world);
            give_the_grants(&world);
            if held {
                world.node.set_foreign_allowance(
                    &alice,
                    &gateway,
                    tranche_allowance_as_the_chain_left_it(None)
                        .as_any()
                        .clone(),
                );
            }

            let plan = flow
                .call(options(
                    "grant.query.renew",
                    request(expires),
                    Some("alice"),
                ))
                .await
                .unwrap();
            assert_eq!(broadcasts(&world), 0);
            flow.call(options(
                "grant.command.renew",
                request(expires),
                Some("alice"),
            ))
            .await
            .unwrap();

            assert_eq!(broadcasts(&world), 1);
            assert_eq!(plan["allowances"].as_array().unwrap().len(), 1, "{plan}");
            assert_eq!(
                plan["allowances"][0]["expiration"],
                expires.map_or_else(
                    || json!({"kind": "until_revoked"}),
                    |_| json!({"kind": "at", "time": "2027-01-10T00:00:00.000000000Z"})
                )
            );
            assert_eq!(
                plan["allowances"][0]["period_spend_limit"],
                json!("32000000uakt")
            );
            assert_eq!(
                allowance_of(&world, GATEWAY).await.allowance,
                *tranche_allowance(expires).as_any()
            );
            let grants = grants_to(&flow, GATEWAY).await;
            let term = expires.map_or_else(
                || json!({"kind": "until_revoked"}),
                |_| json!({"kind": "at", "time": "2027-01-10T00:00:00.000000000Z"}),
            );
            assert_eq!(grants.len(), 2);
            assert!(grants.iter().all(|grant| grant["expiration"] == term));
        }
    }
}

/// A tranche-key's allowance that holds a term, which the chain still queues, is refused by
/// `grant renew` as any key's is.
#[scenario]
async fn a_renewal_of_a_tranche_key_whose_allowance_holds_a_term_is_expiry_pending() {
    let world = tranche_world();
    let flow = flow_on(&world);
    let alice = substitute_public_key("alice").address();
    let gateway = substitute_public_key(GATEWAY).address();
    world.node.set_grant(&alice, &gateway, DRAW_BUDGET, None);
    world.node.set_grant(&alice, &gateway, SETTLE_TRANCHE, None);
    world.node.set_foreign_allowance(
        &alice,
        &gateway,
        tranche_allowance_as_the_chain_left_it(Some(TERM))
            .as_any()
            .clone(),
    );
    let refused = flow
        .call(options(
            "grant.command.renew",
            json!({"grantee": gateway.to_string(), "expires": TERM}),
            Some("alice"),
        ))
        .await
        .unwrap_err();
    assert_eq!(refused.code, "allowance_expiry_pending");
    assert_eq!(broadcasts(&world), 0);
}

/// `--spend-limit` is the total limit of a basic allowance: a delegated key that is no
/// tranche-key without it is `spend_limit_required`, and a tranche-key with it is
/// `spend_limit_not_for_tranche_key`, in the plan and in the command before anything is signed;
/// `grant renew` takes it for the delegations that are no tranche-keys', requires it when one is,
/// and refuses it when every delegation renewed is a tranche-key's.
#[scenario]
async fn the_spend_limit_is_required_of_a_key_that_is_no_tranche_key_and_refused_for_one() {
    let world = tranche_world();
    let flow = flow_on(&world);
    let alice = substitute_public_key("alice").address();
    let gateway = substitute_public_key(GATEWAY).address();
    let deploy = substitute_public_key(DEPLOY).address();
    world.node.set_grant(&alice, &gateway, DRAW_BUDGET, None);
    world.node.set_grant(&alice, &gateway, SETTLE_TRANCHE, None);
    world.node.set_grant(&alice, &deploy, CREATE_SERVICE, None);

    for operation in ["grant.query.create", "grant.command.create"] {
        let refused = flow
            .call(options(
                operation,
                json!({"grantee": deploy.to_string()}),
                Some("alice"),
            ))
            .await
            .unwrap_err();
        assert_eq!(refused.code, "spend_limit_required", "{operation}");
        let refused = flow
            .call(options(
                operation,
                json!({"grantee": gateway.to_string(), "spend_limit": "2000000uakt"}),
                Some("alice"),
            ))
            .await
            .unwrap_err();
        assert_eq!(
            refused.code, "spend_limit_not_for_tranche_key",
            "{operation}"
        );
    }
    for (operation, request, code) in [
        (
            "grant.query.renew",
            json!({"grantee": deploy.to_string()}),
            "spend_limit_required",
        ),
        ("grant.command.renew", json!({}), "spend_limit_required"),
        (
            "grant.query.renew",
            json!({"grantee": gateway.to_string(), "spend_limit": "2000000uakt"}),
            "spend_limit_not_for_tranche_key",
        ),
        (
            "grant.command.renew",
            json!({"grantee": gateway.to_string(), "spend_limit": "2000000uakt"}),
            "spend_limit_not_for_tranche_key",
        ),
    ] {
        let refused = flow
            .call(options(operation, request, Some("alice")))
            .await
            .unwrap_err();
        assert_eq!(refused.code, code, "{operation}");
    }
    assert_eq!(broadcasts(&world), 0);

    // Both delegations renewed at once: the limit is for the one that is no tranche-key.
    flow.call(options(
        "grant.command.renew",
        json!({"spend_limit": "2000000uakt"}),
        Some("alice"),
    ))
    .await
    .unwrap();
    assert_eq!(broadcasts(&world), 1);
}

/// `grant list` shows a periodic allowance as it is: its period, its limit of a period, and
/// `period_can_spend` and `period_reset`, which are `null` until the first fee it pays, since the
/// keeper of `x/feegrant` v0.2.0 sets neither; the first fee sets both. A basic allowance has all
/// four `null`.
#[scenario]
async fn a_list_shows_a_tranche_key_s_period_before_and_after_its_first_fee() {
    use aura_chain_sdk::aura::budget::v1::MsgDrawBudget;
    use x_core::{Delegated, Delegation};

    let world = tranche_world();
    let flow = flow_on(&world);
    flow.call(options(
        "grant.command.create",
        json!({"grantee": address(GATEWAY)}),
        Some("alice"),
    ))
    .await
    .unwrap();
    flow.call(options(
        "grant.command.create",
        json!({"grantee": address(DEPLOY), "spend_limit": "2000000uakt"}),
        Some("alice"),
    ))
    .await
    .unwrap();
    let shown = |list: &Value, grantee: &str| -> Value {
        list["allowances"]
            .as_array()
            .unwrap()
            .iter()
            .find(|allowance| allowance["grantee"] == json!(address(grantee)))
            .unwrap()
            .clone()
    };

    let list = listed(&flow).await;
    let gateway = shown(&list, GATEWAY);
    assert_eq!(gateway["spend_limit"], Value::Null);
    assert_eq!(gateway["period_seconds"], json!(86400));
    assert_eq!(gateway["period_spend_limit"], json!("32000000uakt"));
    assert_eq!(gateway["period_can_spend"], Value::Null);
    assert_eq!(gateway["period_reset"], Value::Null);
    let deploy = shown(&list, DEPLOY);
    for field in [
        "period_seconds",
        "period_spend_limit",
        "period_can_spend",
        "period_reset",
    ] {
        assert_eq!(deploy[field], Value::Null, "{field}");
    }

    // The tranche-key draws a tranche through the chain port: its fee is paid by the allowance.
    let port_set = PortSet::new(simple_ports(&world));
    let context = |keys: Vec<NamedKey>| {
        Rc::new(CallContext::new(CallContextOptions {
            acting_key: None,
            named_keys: keys,
            cancellation: Cancellation::new(),
        }))
    };
    let label = KeyLabel::parse(GATEWAY).unwrap();
    let delegation = Delegation {
        identity: "acme".to_owned(),
        messages: vec![SETTLE_TRANCHE.to_owned(), DRAW_BUDGET.to_owned()],
        hosting_exec_messages: Vec::new(),
    };
    let (reading, _life) = port_set.for_call(CallBinding {
        network: Network::built_in(LOCALNET),
        context: context(Vec::new()),
    });
    let delegated: Delegated = reading
        .chain
        .reading()
        .delegated(&label, delegation)
        .await
        .unwrap();
    let acts_for = delegated.acts_for.to_string();
    let key = NamedKey {
        label: label.clone(),
        public_key: substitute_public_key(GATEWAY),
        delegated: Some(delegated),
    };
    let (ports, _life) = port_set.for_call(CallBinding {
        network: Network::built_in(LOCALNET),
        context: context(vec![key]),
    });
    let messages = vec![TxMessage::of(&MsgDrawBudget {
        signer: acts_for,
        gateway: 1,
        subject: None,
        amount: None,
    })];
    let labels = [label];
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

    let fee: u128 = world.node.delivered_fees().last().unwrap().amount[0]
        .amount
        .parse()
        .unwrap();
    let gateway = shown(&listed(&flow).await, GATEWAY);
    assert_eq!(gateway["period_seconds"], json!(86400));
    assert_eq!(
        gateway["period_can_spend"],
        json!(format!("{}uakt", 32_000_000 - fee))
    );
    assert!(gateway["period_reset"].is_string(), "{gateway}");
}

/// `grant revoke` of a tranche-key, whose grants are exactly `MsgDrawBudget` and
/// `MsgSettleTranche` and which holds an allowance, is the one consent of three messages the vault
/// takes: the revocation of each type, `MsgDrawBudget` first, and of the allowance; the plan says
/// why, whatever order the chain lists the grants in. A key that is no tranche-key is revoked as
/// before, and so is a pair that holds one of the two types alone: `grant revoke` takes a
/// grantee, not a type, so a narrowed revocation does not exist, and the pair is revoked as it is.
#[scenario]
async fn a_revocation_of_a_tranche_key_is_the_three_messages_the_vault_takes() {
    let alice = substitute_public_key("alice").address();
    let gateway = substitute_public_key(GATEWAY).address();
    let steps_of = |plan: &Value| -> Vec<String> {
        plan["plan"]["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| step.as_str().unwrap().to_owned())
            .collect()
    };
    let messages_of = |plan: &Value| -> Vec<String> {
        plan["grants"]
            .as_array()
            .unwrap()
            .iter()
            .map(|grant| grant["message"].as_str().unwrap().to_owned())
            .collect()
    };

    let world = tranche_world();
    let flow = flow_on(&world);
    world.node.set_grant(&alice, &gateway, SETTLE_TRANCHE, None);
    world.node.set_grant(&alice, &gateway, DRAW_BUDGET, None);
    world.node.set_foreign_allowance(
        &alice,
        &gateway,
        tranche_allowance_as_the_chain_left_it(None)
            .as_any()
            .clone(),
    );
    let request = json!({"grantee": gateway.to_string()});
    let plan = flow
        .call(options(
            "grant.query.revoke",
            request.clone(),
            Some("alice"),
        ))
        .await
        .unwrap();
    assert_eq!(messages_of(&plan), [DRAW_BUDGET, SETTLE_TRANCHE]);
    assert!(plan["allowance"].is_object());
    assert!(
        steps_of(&plan)
            .iter()
            .any(|step| step.contains("tranche-key")),
        "{plan}"
    );
    flow.call(options("grant.command.revoke", request, Some("alice")))
        .await
        .unwrap();
    assert_eq!(broadcasts(&world), 1);
    assert!(grants_to(&flow, GATEWAY).await.is_empty());
    let gateway_text = gateway.to_string();
    let left: Vec<Value> = listed(&flow).await["allowances"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|allowance| allowance["grantee"] == json!(gateway_text))
        .cloned()
        .collect();
    assert!(left.is_empty(), "{left:?}");

    // Any other key is revoked as before: no note, the order of the chain.
    let world = tranche_world();
    let flow = flow_on(&world);
    let draw_only = substitute_public_key(DRAW_ONLY).address();
    world.node.set_grant(&alice, &draw_only, DRAW_BUDGET, None);
    world.node.set_allowance(
        &alice,
        &draw_only,
        &[("uakt", 1_000_000)],
        None,
        &[exec_type_url()],
    );
    let plan = flow
        .call(options(
            "grant.query.revoke",
            json!({"grantee": draw_only.to_string()}),
            Some("alice"),
        ))
        .await
        .unwrap();
    assert_eq!(messages_of(&plan), [DRAW_BUDGET]);
    assert!(
        !steps_of(&plan)
            .iter()
            .any(|step| step.contains("tranche-key")),
        "{plan}"
    );

    // A tranche-key without an allowance has none to revoke, so it is revoked as it is.
    let world = tranche_world();
    let flow = flow_on(&world);
    world.node.set_grant(&alice, &gateway, DRAW_BUDGET, None);
    world.node.set_grant(&alice, &gateway, SETTLE_TRANCHE, None);
    let plan = flow
        .call(options(
            "grant.query.revoke",
            json!({"grantee": gateway.to_string()}),
            Some("alice"),
        ))
        .await
        .unwrap();
    assert_eq!(messages_of(&plan), [DRAW_BUDGET, SETTLE_TRANCHE]);
    assert!(plan["allowance"].is_null());
}
