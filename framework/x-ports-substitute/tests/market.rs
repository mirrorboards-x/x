//! The deployments, bids and leases of the substitute node (`x/deployment`, `x/market`,
//! `x/provider` of `aura-node`, as far as the replicas of `x s3 mb` need them): a deployment is
//! checked as the chain checks it and takes its deposit, scripted providers bid on the order, a
//! lease takes one bid and loses the others, and a close returns the deposit. Natively and as
//! WASM: `bin/test-scenarios.sh framework/x-ports-substitute market`.

mod common;

use std::time::Duration;

use aura_chain_sdk::aura::base::attributes::v1::{Attribute, PlacementRequirements};
use aura_chain_sdk::aura::base::deposit::v1::{Deposit, Source};
use aura_chain_sdk::aura::base::resources::v1beta4::{
    Cpu, Gpu, Memory, ResourceValue, Resources, Storage,
};
use aura_chain_sdk::aura::deployment::v1::deployment;
use aura_chain_sdk::aura::deployment::v1::{DeploymentId, DeploymentReclamation};
use aura_chain_sdk::aura::deployment::v1beta4::{DeploymentFilters, QueryDeploymentsRequest};
use aura_chain_sdk::aura::deployment::v1beta4::{
    GroupSpec, MsgCloseDeployment, MsgCreateDeployment, ResourceUnit,
};
use aura_chain_sdk::aura::market::v1::{BidId, LeaseId};
use aura_chain_sdk::aura::market::v1::{LeaseFilters, lease};
use aura_chain_sdk::aura::market::v1beta5::{
    BidFilters, MsgCreateLease, QueryBidsRequest, QueryLeasesRequest, bid,
};
use aura_chain_sdk::cosmos::base::query::v1beta1::PageRequest;
use aura_chain_sdk::cosmos::base::v1beta1::DecCoin;
use pbjson_types::Duration as ChainDuration;
use x_ports::chain::deployment::DEPLOYMENTS;
use x_ports::chain::identity::hosting_account;
use x_ports::chain::market::{BIDS, LEASES};
use x_ports_substitute::ExampleWorld;
use x_ports_substitute::market::{MIN_DEPOSIT, MIN_DEPOSIT_AKT, ScriptedBid};
use x_scenario::scenario;

use common::{address, any_of, ask, balance_of, hosted, refusal, world};

fn value(number: u128) -> Option<ResourceValue> {
    Some(ResourceValue {
        val: number.to_string().into_bytes().into(),
    })
}

fn attribute(key: &str, value: &str) -> Attribute {
    Attribute {
        key: key.to_owned(),
        value: value.to_owned(),
    }
}

/// The group of XS-12: the capability of XS3, one unit of count 1 at the minimum of the chain
/// (10m, 1 Mi) with one persistent volume of class `xs3`, priced in `uact`.
fn group(storage: u128, price: u128) -> GroupSpec {
    GroupSpec {
        name: "xs3".to_owned(),
        requirements: Some(PlacementRequirements {
            signed_by: None,
            attributes: vec![attribute("capabilities/aura/xs3", "true")],
        }),
        resources: vec![ResourceUnit {
            resource: Some(Resources {
                id: 1,
                cpu: Some(Cpu {
                    units: value(10),
                    attributes: vec![],
                }),
                memory: Some(Memory {
                    quantity: value(1 << 20),
                    attributes: vec![],
                }),
                storage: vec![Storage {
                    name: "data".to_owned(),
                    quantity: value(storage),
                    attributes: vec![attribute("class", "xs3"), attribute("persistent", "true")],
                }],
                gpu: Some(Gpu {
                    units: value(0),
                    attributes: vec![],
                }),
                endpoints: vec![],
            }),
            count: 1,
            price: Some(DecCoin {
                denom: "uact".to_owned(),
                amount: (price * 1_000_000_000_000_000_000).to_string(),
            }),
        }],
    }
}

/// The lease of a provider's bid with a reclamation window is closed by the provider only after
/// it has started the reclamation and the window has passed (`LeaseStartReclaim` and `CloseBid` of
/// `aura-node`'s market handler); the close leaves the deployment active, its group paused and no
/// order to bid on.
#[scenario]
async fn a_provider_closes_the_lease_of_its_bid_only_after_starting_the_reclamation_and_its_window()
{
    use aura_chain_sdk::aura::deployment::v1beta4::group;
    use aura_chain_sdk::aura::market::v1::LeaseClosedReason;
    use aura_chain_sdk::aura::market::v1beta5::{MsgCloseBid, MsgLeaseStartReclaim};
    use x_ports::chain::TxMessage;

    let (world, _) = funded();
    let signer = std::rc::Rc::new(x_ports_substitute::SubstituteSigner::with_keys(&[
        "alice",
        "bob",
        "provider-b",
    ]));
    let provider_b = x_ports_substitute::signer::substitute_public_key("provider-b").address();
    world.node.set_account(
        &provider_b,
        x_ports_substitute::chain_node::NodeAccount::base(
            60,
            0,
            vec![("uact".to_owned(), 1_000), ("uakt".to_owned(), 10_000_000)],
        ),
    );
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    next_blocks(&world, 1);
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&MsgCreateLease {
            bid_id: Some(bid_of(5, "provider-b")),
        })],
    )
    .await
    .unwrap();
    let owner = hosting_account(1).to_string();
    let lease_of = |state: &'static str| {
        let request = QueryLeasesRequest {
            filters: Some(LeaseFilters {
                owner: owner.clone(),
                dseq: 5,
                state: state.to_owned(),
                ..Default::default()
            }),
            pagination: None,
        };
        let (world, signer) = (&world, &signer);
        async move {
            ask(world, signer, LEASES, request)
                .await
                .unwrap()
                .leases
                .into_iter()
                .map(|entry| entry.lease.unwrap())
                .collect::<Vec<_>>()
        }
    };
    let id = || LeaseId {
        owner: owner.clone(),
        dseq: 5,
        gseq: 1,
        oseq: 1,
        provider: address("provider-b"),
        bseq: 0,
    };
    let close = |reason: LeaseClosedReason| MsgCloseBid {
        id: Some(bid_of(5, "provider-b")),
        reason: reason as i32,
    };
    let start = |dseq: u64, reason: LeaseClosedReason| MsgLeaseStartReclaim {
        id: Some(LeaseId { dseq, ..id() }),
        reason: reason as i32,
    };
    let send = |message: TxMessage| common::send(&world, &signer, "provider-b", vec![message]);

    // The lease holds the window of its bid, and the reclamation has not begun.
    let held = lease_of("active").await;
    let reclamation = held[0].reclamation.expect("the bid had a window");
    assert_eq!(reclamation.window.unwrap().seconds, 7 * 24 * 60 * 60);
    assert_eq!((reclamation.started_at, reclamation.deadline), (0, 0));
    let early = send(TxMessage::of(&close(LeaseClosedReason::Unspecified))).await;
    assert_eq!(
        refusal(early).1,
        37,
        "market: reclamation not started; call MsgLeaseStartReclaim first"
    );

    // The start needs a provider's reason and a lease that exists.
    let owner_reason = send(TxMessage::of(&start(
        5,
        LeaseClosedReason::LeaseClosedOwner,
    )))
    .await;
    assert_eq!(
        refusal(owner_reason).1,
        33,
        "market: invalid lease closed reason"
    );
    let unknown = send(TxMessage::of(&start(99, LeaseClosedReason::Unspecified))).await;
    assert_eq!(refusal(unknown).1, 7, "market: unknown lease");
    let started = send(TxMessage::of(&start(5, LeaseClosedReason::Unspecified)))
        .await
        .unwrap();
    let begun = lease_of("reclaiming").await;
    assert_eq!(begun.len(), 1);
    assert!(lease_of("active").await.is_empty());
    let reclamation = begun[0].reclamation.unwrap();
    assert_eq!(
        reclamation.started_at,
        i64::try_from(started.height).unwrap()
    );
    let block_time = world.node.block_time().seconds;
    assert_eq!(reclamation.deadline, block_time + 7 * 24 * 60 * 60);
    let again = send(TxMessage::of(&start(5, LeaseClosedReason::Unspecified))).await;
    assert_eq!(refusal(again).1, 10, "market: lease not active");

    // Before the end of the window the provider cannot close it.
    let too_soon = send(TxMessage::of(&close(LeaseClosedReason::Unspecified))).await;
    assert_eq!(
        refusal(too_soon).1,
        38,
        "market: reclamation window has not elapsed"
    );
    world.node.commit_block_at(x_ports::clock::UnixTime {
        seconds: reclamation.deadline,
        nanoseconds: 0,
    });
    send(TxMessage::of(&close(LeaseClosedReason::Unspecified)))
        .await
        .unwrap();

    let closed = lease_of("closed").await;
    assert_eq!(closed.len(), 1);
    assert!(lease_of("reclaiming").await.is_empty());
    let deployments = ask(
        &world,
        &signer,
        DEPLOYMENTS,
        QueryDeploymentsRequest {
            filters: Some(DeploymentFilters {
                owner: owner.clone(),
                dseq: 5,
                ..Default::default()
            }),
            pagination: None,
        },
    )
    .await
    .unwrap();
    let held = &deployments.deployments[0];
    assert_eq!(
        held.deployment.clone().unwrap().state,
        deployment::State::Active as i32,
        "the deployment stays active"
    );
    assert_eq!(held.groups[0].state, group::State::Paused as i32);
    let states: Vec<_> = world
        .market
        .bids_on(5)
        .into_iter()
        .filter(|each| each.id.clone().unwrap().provider == address("provider-b"))
        .map(|each| each.state)
        .collect();
    assert_eq!(states, [bid::State::Closed as i32]);
    let leased = hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&MsgCreateLease {
            bid_id: Some(bid_of(5, "provider-b")),
        })],
    )
    .await;
    assert_eq!(refusal(leased).1, 12, "market: bid not open");
    let again = send(TxMessage::of(&close(LeaseClosedReason::Unspecified))).await;
    assert_eq!(refusal(again).1, 10, "market: lease not active");
}

/// The escrow of a deployment that runs out (`accountSettle` with the payment of its lease
/// overdrawn) closes the lease as `insufficient_funds` and its bid and order, and then the
/// deployment and its group as `insufficient_funds` (the hooks `OnEscrowPaymentClosed` and
/// `OnEscrowAccountClosed` of `x/market` and the escrow's `save`, payments first): the lease is a
/// closed one of a deployment that is closed too.
#[scenario]
async fn the_escrow_that_runs_out_closes_the_lease_and_then_the_deployment_as_insufficient_funds() {
    use aura_chain_sdk::aura::deployment::v1beta4::group;

    let (world, signer) = funded();
    let funds = |dseq| {
        hosted(
            &world,
            &signer,
            "alice",
            1,
            vec![any_of(&creation(dseq, MIN_DEPOSIT))],
        )
    };
    funds(5).await.unwrap();
    funds(6).await.unwrap();
    next_blocks(&world, 1);
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&MsgCreateLease {
            bid_id: Some(bid_of(5, "provider-b")),
        })],
    )
    .await
    .unwrap();
    let owner = hosting_account(1).to_string();
    let hosting_before = balance_of(&world, &hosting_account(1), "uact");
    let market = world.market.clone();
    let outcomes = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = outcomes.clone();
    let of = owner.clone();
    world.node.on_end_block(move |_height, bank| {
        if seen.borrow().is_empty() {
            // The deployment 6 has no lease, so it pays nothing and does not run out.
            let without_lease = market.run_out_escrow(bank, &of, 6);
            let with_lease = market.run_out_escrow(bank, &of, 5);
            seen.borrow_mut().push((without_lease.is_err(), with_lease));
        }
    });
    next_blocks(&world, 1);

    let outcomes = outcomes.take();
    assert_eq!(outcomes.len(), 1);
    assert!(outcomes[0].0, "a deployment with no lease does not run out");
    outcomes[0].1.as_ref().unwrap();
    let leases = ask(
        &world,
        &signer,
        LEASES,
        QueryLeasesRequest {
            filters: Some(LeaseFilters {
                owner: owner.clone(),
                state: "insufficient_funds".to_owned(),
                ..Default::default()
            }),
            pagination: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(leases.leases.len(), 1);
    let lease = leases.leases[0].lease.clone().unwrap();
    assert_eq!(lease.id.unwrap().dseq, 5);
    assert_eq!(
        lease.reason,
        aura_chain_sdk::aura::market::v1::LeaseClosedReason::InsufficientFunds as i32
    );
    let deployments = ask(
        &world,
        &signer,
        DEPLOYMENTS,
        QueryDeploymentsRequest {
            filters: Some(DeploymentFilters {
                owner: owner.clone(),
                dseq: 5,
                ..Default::default()
            }),
            pagination: None,
        },
    )
    .await
    .unwrap();
    let held = &deployments.deployments[0];
    assert_eq!(
        held.deployment.clone().unwrap().state,
        deployment::State::Closed as i32
    );
    assert_eq!(held.groups[0].state, group::State::InsufficientFunds as i32);
    let states: Vec<_> = world
        .market
        .bids_on(5)
        .into_iter()
        .filter(|each| each.id.clone().unwrap().provider == address("provider-b"))
        .map(|each| each.state)
        .collect();
    assert_eq!(states, [bid::State::Closed as i32]);
    assert_eq!(
        balance_of(&world, &hosting_account(1), "uact"),
        hosting_before,
        "what the escrow held is spent, none comes back"
    );
    assert!(
        world.market.deployments()[1].open,
        "the deployment that pays nothing is untouched"
    );
}

fn creation(dseq: u64, deposit: u128) -> MsgCreateDeployment {
    MsgCreateDeployment {
        id: Some(DeploymentId {
            owner: hosting_account(1).to_string(),
            dseq,
        }),
        groups: vec![group(1 << 30, 10)],
        hash: vec![7; 32].into(),
        deposit: Some(Deposit {
            amount: Some(common::coin("uact", deposit)),
            sources: vec![Source::Balance as i32],
        }),
        reclamation: Some(DeploymentReclamation {
            min_window: Some(ChainDuration {
                seconds: 7 * 24 * 60 * 60,
                nanos: 0,
            }),
        }),
    }
}

fn funded() -> (
    ExampleWorld,
    std::rc::Rc<x_ports_substitute::SubstituteSigner>,
) {
    let (world, signer) = world();
    common::fund_hosting(&world, 1, "uact", 20_000_000);

    (world, signer)
}

fn bid_of(dseq: u64, label: &str) -> BidId {
    BidId {
        owner: hosting_account(1).to_string(),
        dseq,
        gseq: 1,
        oseq: 1,
        provider: address(label),
        bseq: 0,
    }
}

#[scenario]
async fn a_deployment_takes_its_deposit_and_the_providers_that_fit_it_bid() {
    let (world, signer) = funded();

    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    next_blocks(&world, 1);

    assert_eq!(
        balance_of(&world, &hosting_account(1), "uact"),
        20_000_000 - MIN_DEPOSIT
    );
    let held = world.market.deployments();
    assert_eq!(
        (held[0].dseq, held[0].escrow(), held[0].open),
        (5, MIN_DEPOSIT, true)
    );
    let bids = ask(
        &world,
        &signer,
        BIDS,
        QueryBidsRequest {
            filters: Some(BidFilters {
                dseq: 5,
                state: "open".to_owned(),
                ..Default::default()
            }),
            pagination: None,
        },
    )
    .await
    .unwrap()
    .bids;
    let mut offered: Vec<(String, String)> = bids
        .iter()
        .map(|entry| {
            let bid = entry.bid.clone().unwrap();
            (bid.id.unwrap().provider, bid.price.unwrap().amount)
        })
        .collect();
    offered.sort();
    let mut wanted: Vec<(String, String)> =
        [("provider-a", 9), ("provider-b", 8), ("provider-c", 7)]
            .map(|(label, price)| {
                (
                    address(label),
                    (price * 1_000_000_000_000_000_000u128).to_string(),
                )
            })
            .to_vec();
    wanted.sort();
    assert_eq!(
        offered, wanted,
        "provider-d has no capability of XS3, and does not bid"
    );
}

#[scenario]
async fn a_lease_takes_one_bid_and_loses_the_others_and_a_close_returns_the_deposit() {
    let (world, signer) = funded();
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    next_blocks(&world, 1);

    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&MsgCreateLease {
            bid_id: Some(bid_of(5, "provider-b")),
        })],
    )
    .await
    .unwrap();
    let states: Vec<(String, i32)> = world
        .market
        .bids_on(5)
        .into_iter()
        .map(|each| (each.id.unwrap().provider, each.state))
        .collect();
    assert_eq!(states.len(), 3);
    for (provider, state) in states {
        let expected = if provider == address("provider-b") {
            bid::State::Active
        } else {
            bid::State::Lost
        };
        assert_eq!(state, expected as i32, "{provider}");
    }
    let again = hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&MsgCreateLease {
            bid_id: Some(bid_of(5, "provider-c")),
        })],
    )
    .await;
    assert_eq!(refusal(again).1, 12, "market: bid not open");

    let close = MsgCloseDeployment {
        id: creation(5, 0).id,
    };
    hosted(&world, &signer, "alice", 1, vec![any_of(&close)])
        .await
        .unwrap();
    // The lease drew 8 uact a block for the blocks between its creation and the close, which
    // the provider got; the rest of the deposit is back.
    let (made, closed) = lease_heights(&world, &signer, 5).await;
    assert_eq!(
        balance_of(&world, &hosting_account(1), "uact"),
        20_000_000 - 8 * u128::try_from(closed - made).unwrap()
    );
    assert!(!world.market.deployments()[0].open);
    let closed = hosted(&world, &signer, "alice", 1, vec![any_of(&close)]).await;
    assert_eq!(refusal(closed).1, 5, "deployment: closed");
}

#[scenario]
async fn the_chain_refuses_a_deployment_a_deposit_or_a_shape_it_does_not_take() {
    let (world, signer) = funded();
    let mut in_akt = creation(5, MIN_DEPOSIT);
    in_akt.deposit.as_mut().unwrap().amount = Some(common::coin("uakt", MIN_DEPOSIT));
    let mut without_gpu = creation(6, MIN_DEPOSIT);
    without_gpu.groups[0].resources[0]
        .resource
        .as_mut()
        .unwrap()
        .gpu = None;
    let mut small_volume = creation(7, MIN_DEPOSIT);
    small_volume.groups[0] = group(1 << 20, 10);
    let mut short_hash = creation(8, MIN_DEPOSIT);
    short_hash.hash = vec![7; 31].into();
    let mut short_window = creation(9, MIN_DEPOSIT);
    short_window.reclamation.as_mut().unwrap().min_window = Some(ChainDuration {
        seconds: 60,
        nanos: 0,
    });
    let mut dear = creation(10, MIN_DEPOSIT);
    dear.groups[0] = group(1 << 30, 10_000_001);

    for (message, code, why) in [
        (
            creation(1, MIN_DEPOSIT - 1),
            20,
            "a deposit below the minimum",
        ),
        (in_akt, 20, "a deposit in uakt"),
        (without_gpu, 19, "a group without a GPU"),
        (small_volume, 19, "a volume below 5 MiB"),
        (short_hash, 10, "a hash of 31 bytes"),
        (short_window, 26, "a window below the market's minimum"),
        (dear, 19, "a price above the most a unit costs"),
    ] {
        let refused = hosted(&world, &signer, "alice", 1, vec![any_of(&message)]).await;
        assert_eq!(refusal(refused).1, code, "{why}");
    }
    assert!(
        world.market.deployments().is_empty(),
        "a refusal leaves nothing"
    );
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(2, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    let twice = hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(2, MIN_DEPOSIT))],
    )
    .await;
    assert_eq!(refusal(twice).1, 3, "deployment: exists");
}

#[scenario]
async fn a_provider_bids_late_never_or_with_a_window_the_order_does_not_take() {
    let (world, signer) = funded();
    let window = |days: u64| Some(Duration::from_secs(days * 24 * 60 * 60));
    let script = |label: &str, window, after_blocks| {
        world.market.script_bid(
            &x_ports_substitute::signer::substitute_public_key(label).address(),
            ScriptedBid {
                price: 5,
                window,
                fraction: 0,
                after_blocks,
            },
        );
    };
    script("provider-a", window(7), Some(2));
    script("provider-b", window(7), None);
    script("provider-c", window(6), Some(0));

    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    assert!(
        world.market.bids_on(5).is_empty(),
        "b never bids, c's window is under the 7 days asked, a is late"
    );
    next_blocks(&world, 2);
    let bids = world.market.bids_on(5);
    assert_eq!(bids.len(), 1);
    assert_eq!(bids[0].id.clone().unwrap().provider, address("provider-a"));
}

/// A bid whose window is outside the bounds of the market's params is refused, whatever the order
/// asks (`CreateBid`: `ErrReclamationWindowInvalid`): above the maximum, and below the minimum a
/// governance proposal raised after the order, though the order's own least is met. The bounds
/// themselves are inside.
#[scenario]
async fn a_bid_with_a_window_outside_the_markets_bounds_is_not_made() {
    let (world, signer) = funded();
    let days = |days: u64| Duration::from_secs(days * 24 * 60 * 60);
    let script = |label: &str, window: Duration| {
        world.market.script_bid(
            &x_ports_substitute::signer::substitute_public_key(label).address(),
            ScriptedBid {
                price: 5,
                window: Some(window),
                fraction: 0,
                after_blocks: Some(3),
            },
        );
    };
    script("provider-a", days(31));
    script("provider-b", days(30));
    script("provider-c", days(7));
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    // The order asks 7 days at least, which `provider-c` offers; the market now wants 8.
    world.market.set_reclamation_bounds(days(8), days(30));

    next_blocks(&world, 4);

    assert_eq!(
        providers_of(&world.market.bids_on(5)),
        [address("provider-b")],
        "a is over the maximum of 30 days, c under the minimum of 8; b's 30 days is the maximum"
    );
}

/// An order refuses a bid once it has `OrderMaxBids` (aura-node 78a30611).
#[scenario]
async fn an_order_takes_no_bid_past_order_max_bids() {
    let (world, signer) = funded();
    world.market.set_order_max_bids(2);

    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    next_blocks(&world, 1);

    assert_eq!(world.market.bids_on(5).len(), 2);
}

/// A bid holds its provider's deposit; a lease refunds the losing bids' and a close of the
/// deployment the open bids'.
#[scenario]
async fn a_lease_and_a_close_refund_the_deposits_of_the_bids_they_close() {
    let (world, signer) = funded();
    world.market.set_bid_deposit(100);
    let providers = ["provider-a", "provider-b", "provider-c"];
    for (number, label) in providers.iter().enumerate() {
        world.node.set_account(
            &x_ports_substitute::signer::substitute_public_key(label).address(),
            x_ports_substitute::chain_node::NodeAccount::base(
                50 + number as u64,
                0,
                vec![("uact".to_owned(), 1_000)],
            ),
        );
    }
    let held = |label: &str| {
        balance_of(
            &world,
            &x_ports_substitute::signer::substitute_public_key(label).address(),
            "uact",
        )
    };
    for dseq in [5, 6] {
        hosted(
            &world,
            &signer,
            "alice",
            1,
            vec![any_of(&creation(dseq, MIN_DEPOSIT))],
        )
        .await
        .unwrap();
    }
    next_blocks(&world, 1);
    assert_eq!(
        providers.map(held),
        [800, 800, 800],
        "a deposit for each of the two orders"
    );

    let lease = MsgCreateLease {
        bid_id: Some(bid_of(5, "provider-b")),
    };
    hosted(&world, &signer, "alice", 1, vec![any_of(&lease)])
        .await
        .unwrap();
    assert_eq!(
        providers.map(held),
        [900, 800, 900],
        "the losers of the order 5 got theirs back"
    );

    let close = MsgCloseDeployment {
        id: creation(6, 0).id,
    };
    hosted(&world, &signer, "alice", 1, vec![any_of(&close)])
        .await
        .unwrap();
    assert_eq!(
        providers.map(held),
        [1_000, 900, 1_000],
        "so did the open bids of the order 6"
    );
}

/// The bounds of a reclamation window in the market's params, in seconds.
async fn reclamation_bounds(
    world: &ExampleWorld,
    signer: &std::rc::Rc<x_ports_substitute::SubstituteSigner>,
) -> (i64, i64) {
    use aura_chain_sdk::aura::market::v1beta5::QueryParamsRequest;
    use x_ports::chain::market::PARAMS;

    let params = ask(world, signer, PARAMS, QueryParamsRequest {})
        .await
        .unwrap()
        .params
        .unwrap();
    let seconds = |window: Option<ChainDuration>| window.unwrap().seconds;

    (
        seconds(params.min_reclamation_window),
        seconds(params.max_reclamation_window),
    )
}

/// The market's params give the bounds of a reclamation window, and a deployment follows them as
/// `CreateDeployment` of `aura-node` does: below the minimum and above the maximum are refused.
#[scenario]
async fn the_markets_params_give_the_reclamation_bounds_a_deployment_must_keep() {
    let (world, signer) = funded();
    let days = |days: u64| Duration::from_secs(days * 24 * 60 * 60);
    assert_eq!(
        reclamation_bounds(&world, &signer).await,
        (60 * 60, 30 * 24 * 60 * 60),
        "the SDK's defaults"
    );

    world.market.set_reclamation_bounds(days(8), days(30));
    assert_eq!(
        reclamation_bounds(&world, &signer).await,
        (8 * 86_400, 30 * 86_400)
    );
    let below = hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await;
    assert_eq!(refusal(below).1, 26, "7 days is below a minimum of 8");

    world.market.set_reclamation_bounds(days(1), days(3));
    let above = hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await;
    assert_eq!(refusal(above).1, 26, "7 days is above a maximum of 3");

    world.market.set_reclamation_bounds(days(7), days(7));
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .expect("exactly the bounds is inside them");
}

/// One block without transactions, a second after the last.
fn next_blocks(world: &ExampleWorld, count: u64) {
    for _ in 0..count {
        let at = world.node.block_time();
        world.node.commit_block_at(x_ports::clock::UnixTime {
            seconds: at.seconds + 1,
            nanoseconds: at.nanoseconds,
        });
    }
}

fn script(world: &ExampleWorld, label: &str, price: u128, after_blocks: Option<u64>) {
    world.market.script_bid(
        &x_ports_substitute::signer::substitute_public_key(label).address(),
        ScriptedBid {
            price,
            window: Some(Duration::from_secs(7 * 24 * 60 * 60)),
            fraction: 0,
            after_blocks,
        },
    );
}

fn providers_of(bids: &[aura_chain_sdk::aura::market::v1beta5::Bid]) -> Vec<String> {
    bids.iter()
        .map(|each| each.id.clone().unwrap().provider)
        .collect()
}

/// A provider bids in a later block than the order's, as it does on a chain (a provider sees the
/// order in a block and bids in a transaction of the next one): a script of 0 blocks is 1.
#[scenario]
async fn a_scripted_bid_lands_at_least_one_block_after_the_order() {
    let (world, signer) = funded();
    for label in ["provider-a", "provider-b", "provider-c"] {
        script(&world, label, 5, Some(0));
    }

    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    // The wait for the transaction to be in a block moves the blocks while bids are due.
    next_blocks(&world, 1);

    let ordered = world.market.deployments()[0].created_at;
    let bids = world.market.bids_on(5);
    assert_eq!(bids.len(), 3);
    for bid in bids {
        assert_eq!(
            u64::try_from(bid.created_at).unwrap(),
            ordered + 1,
            "a block after the order's, not its own"
        );
    }
}

/// `MsgCreateBid` refuses a price above the order's (`order.Price().IsLT(msg.Price)`) and a price
/// of zero (`ErrBidZeroPrice`, in `ValidateBasic`): a bid at exactly the order's price is placed.
#[scenario]
async fn a_bid_at_the_orders_price_is_placed_above_it_or_at_zero_it_is_not() {
    let (world, signer) = funded();
    // The order's price is 10 `uact` a block.
    script(&world, "provider-a", 10, Some(1));
    script(&world, "provider-b", 11, Some(1));
    script(&world, "provider-c", 0, Some(1));

    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    next_blocks(&world, 1);

    assert_eq!(
        providers_of(&world.market.bids_on(5)),
        [address("provider-a")],
        "10 is the order's price; 11 is above it, and 0 is no price"
    );
}

/// The chain's bids query walks the store, whose key is the order and then the provider's
/// address, so the bids of one order come in the order of the providers' addresses, whatever the
/// order they were made in.
#[scenario]
async fn the_bids_of_an_order_come_in_the_order_of_the_providers_addresses() {
    let (world, signer) = funded();
    let mut by_address = ["provider-a", "provider-b", "provider-c"];
    by_address.sort_by_key(|label| address(label));
    // The largest address bids first, the least last.
    for (after, label) in by_address.iter().rev().enumerate() {
        script(&world, label, 5, Some(after as u64 + 1));
    }
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    next_blocks(&world, 3);

    let inserted = providers_of(&world.market.bids_on(5));
    assert_eq!(
        inserted,
        by_address
            .iter()
            .rev()
            .map(|label| address(label))
            .collect::<Vec<_>>(),
        "the substitute keeps them as they were made"
    );
    let asked = ask(
        &world,
        &signer,
        BIDS,
        QueryBidsRequest {
            filters: Some(BidFilters {
                owner: hosting_account(1).to_string(),
                dseq: 5,
                state: "open".to_owned(),
                ..Default::default()
            }),
            pagination: None,
        },
    )
    .await
    .unwrap()
    .bids;
    let asked: Vec<String> = asked
        .into_iter()
        .map(|entry| entry.bid.unwrap().id.unwrap().provider)
        .collect();
    assert_eq!(
        asked,
        by_address.map(address).to_vec(),
        "the query gives them as the chain's store does"
    );
}

/// The close of a deployment closes its order, every bid and the lease, so no provider bids on it
/// later, a lease's bid is closed too, and the deposits of every closed bid go back to its provider.
#[scenario]
async fn the_close_of_a_deployment_closes_the_order_every_bid_and_the_lease() {
    let (world, signer) = funded();
    world.market.set_bid_deposit(100);
    let providers = ["provider-a", "provider-b", "provider-c"];
    for (number, label) in providers.iter().enumerate() {
        world.node.set_account(
            &x_ports_substitute::signer::substitute_public_key(label).address(),
            x_ports_substitute::chain_node::NodeAccount::base(
                50 + number as u64,
                0,
                vec![("uact".to_owned(), 1_000)],
            ),
        );
    }
    let held = |label: &str| {
        balance_of(
            &world,
            &x_ports_substitute::signer::substitute_public_key(label).address(),
            "uact",
        )
    };
    // `provider-c` would bid five blocks after the order, if the order were still open.
    script(&world, "provider-c", 7, Some(5));
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    next_blocks(&world, 1);
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&MsgCreateLease {
            bid_id: Some(bid_of(5, "provider-b")),
        })],
    )
    .await
    .unwrap();
    assert_eq!(
        providers.map(held),
        [1_000, 900, 1_000],
        "b holds its lease's deposit"
    );

    // A second order that no lease took: its two bids are open when the deployment closes.
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(6, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    next_blocks(&world, 1);
    assert_eq!(providers.map(held), [900, 800, 1_000]);

    for dseq in [5, 6] {
        hosted(
            &world,
            &signer,
            "alice",
            1,
            vec![any_of(&MsgCloseDeployment {
                id: creation(dseq, 0).id,
            })],
        )
        .await
        .unwrap();
    }
    next_blocks(&world, 6);

    let states = |dseq: u64| -> Vec<(String, i32)> {
        world
            .market
            .bids_on(dseq)
            .into_iter()
            .map(|each| (each.id.unwrap().provider, each.state))
            .collect()
    };
    assert_eq!(
        states(5),
        [
            (address("provider-a"), bid::State::Lost as i32),
            (address("provider-b"), bid::State::Closed as i32),
        ],
        "the lease's bid is closed with the deployment"
    );
    assert_eq!(
        states(6),
        [
            (address("provider-a"), bid::State::Closed as i32),
            (address("provider-b"), bid::State::Closed as i32),
        ],
        "the order closed with the deployment, so provider-c, which bids 5 blocks after the \
         order, finds none to bid on"
    );
    // The provider of the lease got its deposit back and what the lease drew, 8 uact a block.
    let [a, b, c] = providers.map(held);
    assert_eq!((a, c), (1_000, 1_000));
    let (made, closed) = lease_heights(&world, &signer, 5).await;
    assert_eq!(b, 1_000 + 8 * u128::try_from(closed - made).unwrap());
}

/// `MsgCloseBid`: a provider withdraws its open bid (`CloseBid` of `aura-node`'s market handler),
/// which closes the bid and returns its deposit; the lease of that bid is then refused.
#[scenario]
async fn a_provider_withdraws_an_open_bid_with_msg_close_bid() {
    use aura_chain_sdk::aura::market::v1::LeaseClosedReason;
    use aura_chain_sdk::aura::market::v1beta5::MsgCloseBid;
    use x_ports::chain::TxMessage;

    let (world, _) = funded();
    let signer = std::rc::Rc::new(x_ports_substitute::SubstituteSigner::with_keys(&[
        "alice",
        "bob",
        "provider-b",
    ]));
    world.market.set_bid_deposit(100);
    let provider_b = x_ports_substitute::signer::substitute_public_key("provider-b").address();
    world.node.set_account(
        &provider_b,
        x_ports_substitute::chain_node::NodeAccount::base(
            60,
            0,
            vec![("uact".to_owned(), 1_000), ("uakt".to_owned(), 10_000_000)],
        ),
    );
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    next_blocks(&world, 1);
    assert_eq!(balance_of(&world, &provider_b, "uact"), 900);
    let close = |dseq: u64, reason: LeaseClosedReason| MsgCloseBid {
        id: Some(bid_of(dseq, "provider-b")),
        reason: reason as i32,
    };
    let send = |message: MsgCloseBid| {
        common::send(&world, &signer, "provider-b", vec![TxMessage::of(&message)])
    };

    // The reason must be a provider's (10000..19999), and the bid must exist.
    let owner = send(close(5, LeaseClosedReason::LeaseClosedOwner)).await;
    assert_eq!(refusal(owner).1, 33, "market: invalid lease closed reason");
    let unknown = send(close(99, LeaseClosedReason::Unspecified)).await;
    assert_eq!(refusal(unknown).1, 6, "market: unknown bid");

    send(close(5, LeaseClosedReason::Unspecified))
        .await
        .unwrap();

    let states: Vec<(String, i32)> = world
        .market
        .bids_on(5)
        .into_iter()
        .map(|each| (each.id.unwrap().provider, each.state))
        .collect();
    assert!(states.contains(&(address("provider-b"), bid::State::Closed as i32)));
    assert_eq!(
        balance_of(&world, &provider_b, "uact"),
        1_000,
        "the deposit came back"
    );
    let leased = hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&MsgCreateLease {
            bid_id: Some(bid_of(5, "provider-b")),
        })],
    )
    .await;
    assert_eq!(refusal(leased).1, 12, "market: bid not open");
    // A bid that is not open has no lease to close.
    let again = send(close(5, LeaseClosedReason::Unspecified)).await;
    assert_eq!(refusal(again).1, 8, "market: unknown lease for bid");
}

/// A caller's pause moves the blocks only while a provider has yet to bid on an open order, as a
/// chain's blocks come while a bid is due: with no order nothing moves, and the blocks stop
/// when the last bid has come.
#[scenario]
async fn a_pause_commits_blocks_only_while_a_bid_is_due() {
    use x_ports::network::NetworkRead;

    let (world, signer) = funded();
    script(&world, "provider-a", 5, Some(3));
    script(&world, "provider-b", 5, None);
    script(&world, "provider-c", 5, None);
    let before = world.node.height();
    world.network.pause(Duration::from_secs(5)).await;
    assert_eq!(world.node.height(), before, "no order, no block");

    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    let ordered = world.market.deployments()[0].created_at;
    world.network.pause(Duration::from_secs(10)).await;

    assert_eq!(
        world.node.height(),
        ordered + 3,
        "the blocks stop with the bid"
    );
    assert_eq!(world.market.bids_on(5).len(), 1);
}

/// The deployments query as `aura-node`'s `Querier.Deployments` answers it: by owner, the active
/// and the closed unless a state is named, in the order of the sequence, with each deployment's
/// groups, and in pages that `next_key` chains.
#[scenario]
async fn the_deployments_query_gives_an_owners_deployments_by_state_with_their_groups_in_pages() {
    let (world, signer) = funded();
    for dseq in [5, 6, 7] {
        let mut named = creation(dseq, MIN_DEPOSIT);
        named.groups[0].name = format!("place-{dseq}");
        hosted(&world, &signer, "alice", 1, vec![any_of(&named)])
            .await
            .unwrap();
    }
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&MsgCloseDeployment {
            id: creation(6, 0).id,
        })],
    )
    .await
    .unwrap();
    world
        .market
        .add_foreign_deployment(&address("bob"), 8, world.node.height());
    let owner = hosting_account(1).to_string();
    let ask_for = |state: &str, pagination: Option<PageRequest>| {
        let request = QueryDeploymentsRequest {
            filters: Some(DeploymentFilters {
                owner: owner.clone(),
                state: state.to_owned(),
                ..Default::default()
            }),
            pagination,
        };
        ask(&world, &signer, DEPLOYMENTS, request)
    };
    let seen = |response: &aura_chain_sdk::aura::deployment::v1beta4::QueryDeploymentsResponse| {
        response
            .deployments
            .iter()
            .map(|entry| {
                let deployment = entry.deployment.clone().unwrap();
                (
                    deployment.id.unwrap().dseq,
                    deployment.state,
                    entry.groups[0].group_spec.clone().unwrap().name,
                    deployment.hash.len(),
                )
            })
            .collect::<Vec<_>>()
    };

    let active = ask_for("active", None).await.unwrap();
    assert_eq!(
        seen(&active),
        [
            (5, 1, "place-5".to_owned(), 32),
            (7, 1, "place-7".to_owned(), 32)
        ]
    );
    assert_eq!(
        seen(&ask_for("closed", None).await.unwrap()),
        [(6, 2, "place-6".to_owned(), 32)]
    );
    let every = ask_for("", None).await.unwrap();
    assert_eq!(
        seen(&every).iter().map(|row| row.0).collect::<Vec<_>>(),
        [5, 6, 7],
        "without a state the chain gives the active and the closed"
    );
    let first = ask_for(
        "",
        Some(PageRequest {
            limit: 2,
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    let key = first.pagination.clone().unwrap().next_key;
    assert_eq!(seen(&first).len(), 2);
    assert!(!key.is_empty());
    let second = ask_for(
        "",
        Some(PageRequest {
            key,
            limit: 2,
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    assert_eq!(
        seen(&second).iter().map(|row| row.0).collect::<Vec<_>>(),
        [7]
    );
    assert!(second.pagination.unwrap().next_key.is_empty());
    let invalid = ask_for("lost", None).await.unwrap_err();
    assert_eq!(
        (invalid.codespace.as_str(), invalid.code),
        ("sdk", 18),
        "{invalid:?}"
    );
}

/// The leases query as `aura-node`'s `Querier.Leases` answers it: a lease is made by
/// `MsgCreateLease` and closed by the close of its deployment, and is found by owner and sequence
/// in every state unless one is named.
#[scenario]
async fn the_leases_query_gives_the_lease_of_a_deployment_until_its_close_in_the_state_it_is_in() {
    let (world, signer) = funded();
    for dseq in [5, 6] {
        hosted(
            &world,
            &signer,
            "alice",
            1,
            vec![any_of(&creation(dseq, MIN_DEPOSIT))],
        )
        .await
        .unwrap();
    }
    next_blocks(&world, 1);
    for (dseq, provider) in [(5, "provider-b"), (6, "provider-c")] {
        hosted(
            &world,
            &signer,
            "alice",
            1,
            vec![any_of(&MsgCreateLease {
                bid_id: Some(bid_of(dseq, provider)),
            })],
        )
        .await
        .unwrap();
    }
    let owner = hosting_account(1).to_string();
    let leases = |dseq: u64, state: &str| {
        let request = QueryLeasesRequest {
            filters: Some(LeaseFilters {
                owner: owner.clone(),
                dseq,
                state: state.to_owned(),
                ..Default::default()
            }),
            pagination: None,
        };
        let world = &world;
        let signer = &signer;
        async move {
            ask(world, signer, LEASES, request)
                .await
                .unwrap()
                .leases
                .into_iter()
                .map(|entry| entry.lease.unwrap())
                .collect::<Vec<_>>()
        }
    };

    let held = leases(5, "").await;
    assert_eq!(held.len(), 1);
    let id = held[0].id.clone().unwrap();
    assert_eq!(
        (
            id.owner.as_str(),
            id.dseq,
            id.gseq,
            id.oseq,
            id.provider.as_str(),
            id.bseq
        ),
        (owner.as_str(), 5, 1, 1, address("provider-b").as_str(), 0)
    );
    assert_eq!(held[0].state, lease::State::Active as i32);
    assert_eq!(held[0].price.clone().unwrap().denom, "uact");
    assert_eq!(
        leases(0, "").await.len(),
        2,
        "no sequence names every deployment's"
    );
    assert!(leases(5, "closed").await.is_empty());

    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&MsgCloseDeployment {
            id: creation(5, 0).id,
        })],
    )
    .await
    .unwrap();
    let closed = leases(5, "").await;
    assert_eq!(
        closed.iter().map(|each| each.state).collect::<Vec<_>>(),
        [lease::State::Closed as i32],
        "the lease stays, closed"
    );
    assert!(leases(5, "active").await.is_empty());
    assert_eq!(leases(6, "active").await.len(), 1);
    let invalid = ask(
        &world,
        &signer,
        LEASES,
        QueryLeasesRequest {
            filters: Some(LeaseFilters {
                state: "lost".to_owned(),
                ..Default::default()
            }),
            pagination: None,
        },
    )
    .await
    .unwrap_err();
    assert_eq!((invalid.codespace.as_str(), invalid.code), ("sdk", 18));
}

/// A provider closes the lease of its bid in the very second its reclamation window ends, not a
/// second before (`ctx.BlockTime().Unix() < lease.Reclamation.Deadline` of `CloseBid`), and the
/// close closes the order too: no provider bids on it afterwards, and the deployment stays
/// active with a paused group.
#[scenario]
async fn a_provider_closes_at_the_deadline_itself_and_the_order_is_closed_after_it() {
    use aura_chain_sdk::aura::market::v1::LeaseClosedReason;
    use aura_chain_sdk::aura::market::v1beta5::{MsgCloseBid, MsgLeaseStartReclaim};
    use x_ports::chain::TxMessage;

    let (world, _) = funded();
    let signer = std::rc::Rc::new(x_ports_substitute::SubstituteSigner::with_keys(&[
        "alice",
        "bob",
        "provider-b",
    ]));
    let provider_b = x_ports_substitute::signer::substitute_public_key("provider-b").address();
    world.node.set_account(
        &provider_b,
        x_ports_substitute::chain_node::NodeAccount::base(
            60,
            0,
            vec![("uact".to_owned(), 1_000), ("uakt".to_owned(), 10_000_000)],
        ),
    );
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    next_blocks(&world, 1);
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&MsgCreateLease {
            bid_id: Some(bid_of(5, "provider-b")),
        })],
    )
    .await
    .unwrap();
    let owner = hosting_account(1).to_string();
    let send = |message: TxMessage| common::send(&world, &signer, "provider-b", vec![message]);
    send(TxMessage::of(&MsgLeaseStartReclaim {
        id: Some(LeaseId {
            owner: owner.clone(),
            dseq: 5,
            gseq: 1,
            oseq: 1,
            provider: address("provider-b"),
            bseq: 0,
        }),
        reason: LeaseClosedReason::Unspecified as i32,
    }))
    .await
    .unwrap();
    let deadline = ask(
        &world,
        &signer,
        LEASES,
        QueryLeasesRequest {
            filters: Some(LeaseFilters {
                owner: owner.clone(),
                dseq: 5,
                state: "reclaiming".to_owned(),
                ..Default::default()
            }),
            pagination: None,
        },
    )
    .await
    .unwrap()
    .leases[0]
        .lease
        .clone()
        .unwrap()
        .reclamation
        .unwrap()
        .deadline;
    let close = || {
        TxMessage::of(&MsgCloseBid {
            id: Some(bid_of(5, "provider-b")),
            reason: LeaseClosedReason::Unspecified as i32,
        })
    };
    // The transaction's block comes a second after the last: one second before the deadline it is
    // too soon, and at the deadline itself it goes through.
    world.node.commit_block_at(x_ports::clock::UnixTime {
        seconds: deadline - 3,
        nanoseconds: 0,
    });
    let early = send(close()).await;
    assert_eq!(refusal(early).1, 38, "a second before the deadline");
    world.node.commit_block_at(x_ports::clock::UnixTime {
        seconds: deadline - 1,
        nanoseconds: 0,
    });
    send(close()).await.unwrap();
    assert_eq!(
        world.node.block_time().seconds,
        deadline,
        "the close is in the block of the deadline's second"
    );

    // A provider that has not bid yet bids on any open order; the order of the deployment is closed, so it does not.
    let before = providers_of(&world.market.bids_on(5));
    let late = x_ports_substitute::signer::substitute_public_key("provider-late").address();
    world.market.add_provider(
        &late,
        &[
            ("capabilities/aura/xs3", "true"),
            ("capabilities/storage/1/class", "xs3"),
            ("capabilities/storage/1/persistent", "true"),
        ],
    );
    script(&world, "provider-late", 7, Some(1));
    next_blocks(&world, 4);
    assert_eq!(
        providers_of(&world.market.bids_on(5)),
        before,
        "no bid after the close"
    );
}

// The escrow account of a deployment (`x/escrow` of aura-node, step 14b of XS3 1a): a lease draws
// its price every block, a deposit is an entry of its depositor, and a close pays each back.

fn escrow_id(dseq: u64) -> aura_chain_sdk::aura::escrow::id::v1::Account {
    aura_chain_sdk::aura::escrow::id::v1::Account {
        scope: aura_chain_sdk::aura::escrow::id::v1::Scope::Deployment as i32,
        xid: format!("{}/{dseq}", hosting_account(1)),
    }
}

fn deposit_into(dseq: u64, amount: u128) -> aura_chain_sdk::aura::escrow::v1::MsgAccountDeposit {
    aura_chain_sdk::aura::escrow::v1::MsgAccountDeposit {
        signer: hosting_account(1).to_string(),
        id: Some(escrow_id(dseq)),
        deposit: Some(Deposit {
            amount: Some(common::coin("uact", amount)),
            sources: vec![Source::Balance as i32],
        }),
    }
}

/// The lease of the deployment `dseq` as the chain keeps it: the height it was made at and the
/// height it closed at.
async fn lease_heights(
    world: &ExampleWorld,
    signer: &std::rc::Rc<x_ports_substitute::SubstituteSigner>,
    dseq: u64,
) -> (i64, i64) {
    let leases = ask(
        world,
        signer,
        LEASES,
        QueryLeasesRequest {
            filters: Some(LeaseFilters {
                owner: hosting_account(1).to_string(),
                dseq,
                ..Default::default()
            }),
            pagination: None,
        },
    )
    .await
    .unwrap();
    let lease = leases.leases[0].lease.clone().unwrap();

    (lease.created_at, lease.closed_on)
}

async fn leased(
    world: &ExampleWorld,
    signer: &std::rc::Rc<x_ports_substitute::SubstituteSigner>,
    dseq: u64,
    deposit: u128,
) {
    hosted(
        world,
        signer,
        "alice",
        1,
        vec![any_of(&creation(dseq, deposit))],
    )
    .await
    .unwrap();
    next_blocks(world, 1);
    hosted(
        world,
        signer,
        "alice",
        1,
        vec![any_of(&MsgCreateLease {
            bid_id: Some(bid_of(dseq, "provider-b")),
        })],
    )
    .await
    .unwrap();
}

#[scenario]
async fn a_lease_draws_its_price_every_block_and_the_close_pays_the_provider_and_refunds_the_rest()
{
    let (world, signer) = funded();
    let provider = x_ports_substitute::signer::substitute_public_key("provider-b").address();
    let before = balance_of(&world, &provider, "uact");
    leased(&world, &signer, 5, MIN_DEPOSIT).await;
    next_blocks(&world, 10);

    let close = MsgCloseDeployment {
        id: creation(5, 0).id,
    };
    hosted(&world, &signer, "alice", 1, vec![any_of(&close)])
        .await
        .unwrap();

    let (made, closed) = lease_heights(&world, &signer, 5).await;
    let drawn = 8 * u128::try_from(closed - made).unwrap();
    assert!(drawn >= 80, "ten blocks and more passed: {drawn}");
    assert_eq!(balance_of(&world, &provider, "uact") - before, drawn);
    assert_eq!(
        balance_of(&world, &hosting_account(1), "uact"),
        20_000_000 - drawn,
        "what the lease did not draw comes back to the depositor"
    );
}

#[scenario]
async fn an_escrow_a_lease_has_drained_pays_the_provider_all_and_returns_nothing() {
    let (world, signer) = funded();
    world.market.set_min_deposit(100);
    let provider = x_ports_substitute::signer::substitute_public_key("provider-b").address();
    let before = balance_of(&world, &provider, "uact");
    leased(&world, &signer, 5, 100).await;
    // 8 uact a block draw 100 uact in 13 blocks.
    next_blocks(&world, 20);

    let close = MsgCloseDeployment {
        id: creation(5, 0).id,
    };
    hosted(&world, &signer, "alice", 1, vec![any_of(&close)])
        .await
        .unwrap();

    assert_eq!(balance_of(&world, &provider, "uact") - before, 100);
    assert_eq!(
        balance_of(&world, &hosting_account(1), "uact"),
        20_000_000 - 100
    );
}

#[scenario]
async fn the_owners_deposits_merge_into_the_entry_of_its_creation_and_the_close_pays_it_back_whole()
{
    let (world, signer) = funded();
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();

    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![
            any_of(&deposit_into(5, 3_000_000)),
            any_of(&deposit_into(5, 1_000)),
        ],
    )
    .await
    .unwrap();

    assert_eq!(
        balance_of(&world, &hosting_account(1), "uact"),
        20_000_000 - MIN_DEPOSIT - 3_001_000
    );
    let shown = ask(
        &world,
        &signer,
        DEPLOYMENTS,
        QueryDeploymentsRequest {
            filters: Some(DeploymentFilters {
                owner: hosting_account(1).to_string(),
                dseq: 5,
                ..Default::default()
            }),
            pagination: None,
        },
    )
    .await
    .unwrap();
    let account = shown.deployments[0]
        .escrow_account
        .clone()
        .unwrap()
        .state
        .unwrap();
    let held: Vec<String> = account
        .deposits
        .iter()
        .map(|entry| entry.balance.clone().unwrap().amount)
        .collect();
    let atoms = |amount: u128| (amount * 1_000_000_000_000_000_000).to_string();
    // The owner's deposits from its balance merge into the entry of the creation (the escrow
    // cut, aura-node aed68a15 R1): one entry, in its place.
    assert_eq!(held, [atoms(MIN_DEPOSIT + 3_001_000)]);
    assert_eq!(account.funds[0].amount, atoms(MIN_DEPOSIT + 3_001_000));
    let close = MsgCloseDeployment {
        id: creation(5, 0).id,
    };
    hosted(&world, &signer, "alice", 1, vec![any_of(&close)])
        .await
        .unwrap();
    assert_eq!(balance_of(&world, &hosting_account(1), "uact"), 20_000_000);
}

#[scenario]
async fn a_deposit_into_an_escrow_that_is_closed_or_is_not_there_is_refused_by_the_escrow() {
    let (world, signer) = funded();
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();

    let unknown = hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&deposit_into(6, 1_000))],
    )
    .await;
    let (codespace, code, _) = refusal(unknown);
    assert_eq!(
        (codespace.as_str(), code),
        ("escrow", 3),
        "account not found"
    );
    let close = MsgCloseDeployment {
        id: creation(5, 0).id,
    };
    hosted(&world, &signer, "alice", 1, vec![any_of(&close)])
        .await
        .unwrap();
    let closed = hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&deposit_into(5, 1_000))],
    )
    .await;
    let (codespace, code, _) = refusal(closed);
    assert_eq!((codespace.as_str(), code), ("escrow", 2), "account closed");
}

#[scenario]
async fn a_deposit_into_an_account_stored_as_open_adds_an_entry_and_settles_nothing_even_when_its_funds_ran_dry()
 {
    let (world, signer) = funded();
    world.market.set_min_deposit(100);
    let provider = x_ports_substitute::signer::substitute_public_key("provider-b").address();
    let before = balance_of(&world, &provider, "uact");
    leased(&world, &signer, 5, 100).await;
    // The 100 uact are drawn 13 blocks after the lease, but nothing settles the account, and
    // `AccountDeposit` (keeper.go:479-527 of aed68a15) settles only an account stored as
    // overdrawn (`if acc.State.State == etypes.StateOverdrawn`, :493); an account stored as open,
    // which no settlement has found overdrawn, takes the deposit and is saved.
    next_blocks(&world, 20);
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&deposit_into(5, 1_000))],
    )
    .await
    .unwrap();
    assert_eq!(
        balance_of(&world, &provider, "uact"),
        before,
        "no settlement"
    );

    let close = MsgCloseDeployment {
        id: creation(5, 0).id,
    };
    hosted(&world, &signer, "alice", 1, vec![any_of(&close)])
        .await
        .unwrap();

    // The close settles all the blocks of the lease, and the top-up pays them.
    let (made, closed) = lease_heights(&world, &signer, 5).await;
    let drawn = 8 * u128::try_from(closed - made).unwrap();
    assert!(drawn > 100);
    assert_eq!(balance_of(&world, &provider, "uact") - before, drawn);
    assert_eq!(
        balance_of(&world, &hosting_account(1), "uact"),
        20_000_000 - drawn
    );
}

// Step 14b-1, fix round: the escrow as the chain keeps it (`x/escrow`, `x/market` hooks).

fn address_of(label: &str) -> x_core::Address {
    x_ports_substitute::signer::substitute_public_key(label).address()
}

async fn close_deployment(
    world: &ExampleWorld,
    signer: &std::rc::Rc<x_ports_substitute::SubstituteSigner>,
    dseq: u64,
) {
    let close = MsgCloseDeployment {
        id: creation(dseq, 0).id,
    };
    hosted(world, signer, "alice", 1, vec![any_of(&close)])
        .await
        .unwrap();
}

/// The escrow account of the deployment `dseq` as the deployments query shows it, in any state.
async fn escrow_shown(
    world: &ExampleWorld,
    signer: &std::rc::Rc<x_ports_substitute::SubstituteSigner>,
    dseq: u64,
) -> Option<aura_chain_sdk::aura::escrow::types::v1::AccountState> {
    let shown = ask(
        world,
        signer,
        DEPLOYMENTS,
        QueryDeploymentsRequest {
            filters: Some(DeploymentFilters {
                owner: hosting_account(1).to_string(),
                dseq,
                ..Default::default()
            }),
            pagination: None,
        },
    )
    .await
    .unwrap();

    shown.deployments[0]
        .escrow_account
        .clone()
        .and_then(|account| account.state)
}

#[scenario]
async fn a_lease_its_provider_closed_draws_nothing_after_its_close() {
    use aura_chain_sdk::aura::market::v1::LeaseClosedReason;
    use aura_chain_sdk::aura::market::v1beta5::{MsgCloseBid, MsgLeaseStartReclaim};
    use x_ports::chain::TxMessage;

    let (world, _) = funded();
    let signer = std::rc::Rc::new(x_ports_substitute::SubstituteSigner::with_keys(&[
        "alice",
        "bob",
        "provider-b",
    ]));
    let provider_b = address_of("provider-b");
    world.node.set_account(
        &provider_b,
        x_ports_substitute::chain_node::NodeAccount::base(
            60,
            0,
            vec![("uact".to_owned(), 1_000), ("uakt".to_owned(), 10_000_000)],
        ),
    );
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    next_blocks(&world, 1);
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&MsgCreateLease {
            bid_id: Some(bid_of(5, "provider-b")),
        })],
    )
    .await
    .unwrap();
    let owner = hosting_account(1).to_string();
    let send = |message: TxMessage| common::send(&world, &signer, "provider-b", vec![message]);
    send(TxMessage::of(&MsgLeaseStartReclaim {
        id: Some(LeaseId {
            owner: owner.clone(),
            dseq: 5,
            gseq: 1,
            oseq: 1,
            provider: address("provider-b"),
            bseq: 0,
        }),
        reason: LeaseClosedReason::Unspecified as i32,
    }))
    .await
    .unwrap();
    let deadline = ask(
        &world,
        &signer,
        LEASES,
        QueryLeasesRequest {
            filters: Some(LeaseFilters {
                owner: owner.clone(),
                dseq: 5,
                state: "reclaiming".to_owned(),
                ..Default::default()
            }),
            pagination: None,
        },
    )
    .await
    .unwrap()
    .leases[0]
        .lease
        .clone()
        .unwrap()
        .reclamation
        .unwrap()
        .deadline;
    world.node.commit_block_at(x_ports::clock::UnixTime {
        seconds: deadline - 1,
        nanoseconds: 0,
    });
    send(TxMessage::of(&MsgCloseBid {
        id: Some(bid_of(5, "provider-b")),
        reason: LeaseClosedReason::Unspecified as i32,
    }))
    .await
    .unwrap();
    let paid_at_its_close = balance_of(&world, &provider_b, "uact");
    next_blocks(&world, 50);

    close_deployment(&world, &signer, 5).await;

    // `CloseBid` runs `PaymentClose`, which settles to its block, pays the provider and closes the
    // payment, so the owner's close 51 blocks later draws nothing more.
    let (made, closed) = lease_heights(&world, &signer, 5).await;
    assert!(
        closed > made,
        "the provider closed the lease after it was made"
    );
    let drawn = paid_at_its_close - 1_000;
    assert!(drawn > 0, "the provider was paid at its close");
    assert_eq!(
        drawn,
        8 * u128::try_from(closed - made).unwrap(),
        "the provider was paid 8 `uact` for each block from the lease to its own close"
    );
    assert_eq!(
        balance_of(&world, &provider_b, "uact"),
        paid_at_its_close,
        "the provider is paid for the blocks of its lease only"
    );
    assert_eq!(
        balance_of(&world, &hosting_account(1), "uact"),
        20_000_000 - drawn,
        "the owner gets back all the lease did not draw before its provider closed it"
    );
}

#[scenario]
async fn the_payment_of_a_lease_truncates_what_it_draws_to_whole_uact() {
    let (world, signer) = funded();
    // 1 and a third of a uact a block: no number of blocks makes a whole amount.
    world.market.script_bid(
        &address_of("provider-b"),
        ScriptedBid {
            price: 1,
            window: Some(Duration::from_secs(7 * 24 * 60 * 60)),
            fraction: 333_333_333_333_333_333,
            after_blocks: Some(1),
        },
    );
    let provider = address_of("provider-b");
    let before = balance_of(&world, &provider, "uact");
    leased(&world, &signer, 5, MIN_DEPOSIT).await;
    next_blocks(&world, 10);

    close_deployment(&world, &signer, 5).await;

    // `TruncateDec` of rate times blocks: whole `uact`, and the escrow draws that much.
    let (made, closed) = lease_heights(&world, &signer, 5).await;
    let blocks = u128::try_from(closed - made).unwrap();
    let drawn = 1_333_333_333_333_333_333 * blocks / 1_000_000_000_000_000_000;
    assert_eq!(balance_of(&world, &provider, "uact") - before, drawn);
    assert_eq!(
        balance_of(&world, &hosting_account(1), "uact"),
        20_000_000 - drawn
    );
}

#[scenario]
async fn an_escrow_draws_its_oldest_entry_first_and_pays_each_depositor_back_its_own_remainder() {
    let (world, signer) = funded();
    third_parties(&world, &["bob"]);
    let bob = address_of("bob");
    let before = balance_of(&world, &bob, "uact");
    leased(&world, &signer, 5, MIN_DEPOSIT).await;
    // The escrow takes a third party's deposit at the minimum, as the chain does.
    deposit_by(
        &world,
        &signer,
        "bob",
        5,
        "uact",
        MIN_DEPOSIT,
        vec![Source::Balance as i32],
    )
    .await
    .unwrap();
    assert_eq!(balance_of(&world, &bob, "uact"), before - MIN_DEPOSIT);
    next_blocks(&world, 10);

    close_deployment(&world, &signer, 5).await;

    let (made, closed) = lease_heights(&world, &signer, 5).await;
    let drawn = 8 * u128::try_from(closed - made).unwrap();
    assert!(drawn < MIN_DEPOSIT);
    assert_eq!(
        balance_of(&world, &bob, "uact"),
        before,
        "the newer entry of another depositor comes back whole to that depositor"
    );
    assert_eq!(
        balance_of(&world, &hosting_account(1), "uact"),
        20_000_000 - drawn,
        "the first entry paid all the lease drew"
    );
}

#[scenario]
async fn only_uact_is_drawn_and_an_entry_in_another_denomination_comes_back_whole() {
    let (world, signer) = funded();
    third_parties(&world, &["bob"]);
    hosting_holds(&world, 20_000_000, 1_000_000);
    world.market.set_min_deposit(100);
    let provider = address_of("provider-b");
    let bob = address_of("bob");
    let before = balance_of(&world, &provider, "uact");
    let akt_before = balance_of(&world, &bob, "uakt");
    let provider_akt = balance_of(&world, &provider, "uakt");
    leased(&world, &signer, 5, 100).await;
    // The owner takes `uakt` into the account first, so that a third party may deposit in it.
    deposit_of(&world, &signer, 5, "uakt", 7).await;
    deposit_by(
        &world,
        &signer,
        "bob",
        5,
        "uakt",
        MIN_DEPOSIT_AKT,
        vec![Source::Balance as i32],
    )
    .await
    .unwrap();
    // The transaction's fee is in `uakt` too: the deposit and the fee left the account.
    let akt_after_deposit = balance_of(&world, &bob, "uakt");
    assert!(akt_before - akt_after_deposit >= MIN_DEPOSIT_AKT);
    // 8 uact a block draw the 100 uact in 13 blocks.
    next_blocks(&world, 20);

    close_deployment(&world, &signer, 5).await;

    assert_eq!(balance_of(&world, &provider, "uact") - before, 100);
    assert_eq!(
        balance_of(&world, &bob, "uakt"),
        akt_after_deposit + MIN_DEPOSIT_AKT,
        "the third party's entry comes back whole"
    );
    assert_eq!(
        balance_of(&world, &hosting_account(1), "uakt"),
        1_000_000,
        "the owner's comes back to the hosting account"
    );
    assert_eq!(
        balance_of(&world, &provider, "uakt"),
        provider_akt,
        "none of it is paid"
    );
}

#[scenario]
async fn an_owners_close_closes_the_lease_unspecified_or_as_insufficient_funds_when_it_overdraws() {
    use aura_chain_sdk::aura::deployment::v1beta4::group;
    use aura_chain_sdk::aura::market::v1::LeaseClosedReason;

    let (world, signer) = funded();
    world.market.set_min_deposit(100);
    leased(&world, &signer, 5, 100).await;
    leased(&world, &signer, 6, MIN_DEPOSIT).await;
    next_blocks(&world, 20);
    let lease_of = |dseq| {
        let signer = signer.clone();
        let world = &world;
        async move {
            ask(
                world,
                &signer,
                LEASES,
                QueryLeasesRequest {
                    filters: Some(LeaseFilters {
                        owner: hosting_account(1).to_string(),
                        dseq,
                        ..Default::default()
                    }),
                    pagination: None,
                },
            )
            .await
            .unwrap()
            .leases[0]
                .lease
                .clone()
                .unwrap()
        }
    };

    close_deployment(&world, &signer, 6).await;
    close_deployment(&world, &signer, 5).await;

    let paid = lease_of(6).await;
    assert_eq!(paid.state, lease::State::Closed as i32);
    assert_eq!(paid.reason, LeaseClosedReason::Unspecified as i32);
    let overdrawn = lease_of(5).await;
    assert_eq!(overdrawn.state, lease::State::InsufficientFunds as i32);
    assert_eq!(
        overdrawn.reason,
        LeaseClosedReason::InsufficientFunds as i32
    );
    let shown = ask(
        &world,
        &signer,
        DEPLOYMENTS,
        QueryDeploymentsRequest {
            filters: Some(DeploymentFilters {
                owner: hosting_account(1).to_string(),
                dseq: 5,
                ..Default::default()
            }),
            pagination: None,
        },
    )
    .await
    .unwrap();
    assert_eq!(
        shown.deployments[0].groups[0].state,
        group::State::InsufficientFunds as i32
    );
}

#[scenario]
async fn the_deployments_query_shows_the_escrow_of_a_closed_deployment_with_every_denomination_and_the_negative_funds_of_an_overdraft()
 {
    let (world, signer) = funded();
    third_parties(&world, &["bob"]);
    hosting_holds(&world, 20_000_000, 1_000_000);
    world.market.set_min_deposit(100);
    leased(&world, &signer, 5, 100).await;
    deposit_of(&world, &signer, 5, "uakt", 7).await;
    deposit_by(
        &world,
        &signer,
        "bob",
        5,
        "uakt",
        MIN_DEPOSIT_AKT,
        vec![Source::Balance as i32],
    )
    .await
    .unwrap();
    next_blocks(&world, 20);

    close_deployment(&world, &signer, 5).await;

    let account = escrow_shown(&world, &signer, 5)
        .await
        .expect("the chain shows the account of a closed deployment");
    assert_eq!(
        account.state,
        aura_chain_sdk::aura::escrow::types::v1::State::Overdrawn as i32
    );
    assert!(
        account.deposits.is_empty(),
        "the close paid every entry back"
    );
    let (made, closed) = lease_heights(&world, &signer, 5).await;
    let owed = 8 * u128::try_from(closed - made).unwrap() - 100;
    let atoms = 1_000_000_000_000_000_000_i128;
    let funds: Vec<(String, String)> = account
        .funds
        .iter()
        .map(|funds| (funds.denom.clone(), funds.amount.clone()))
        .collect();
    assert_eq!(
        funds,
        [
            (
                "uact".to_owned(),
                (-(i128::try_from(owed).unwrap()) * atoms).to_string()
            ),
            ("uakt".to_owned(), "0".to_owned()),
        ],
        "every denomination the account took, uact below zero by what the lease was owed"
    );
}

#[scenario]
async fn the_escrow_that_runs_out_pays_the_provider_all_it_held_and_refunds_the_other_denominations()
 {
    let (world, signer) = funded();
    third_parties(&world, &["bob"]);
    hosting_holds(&world, 20_000_000, 1_000_000);
    world.market.set_min_deposit(100);
    let provider = address_of("provider-b");
    let bob = address_of("bob");
    let before = balance_of(&world, &provider, "uact");
    let akt_before = balance_of(&world, &bob, "uakt");
    leased(&world, &signer, 5, 100).await;
    deposit_of(&world, &signer, 5, "uakt", 7).await;
    deposit_by(
        &world,
        &signer,
        "bob",
        5,
        "uakt",
        MIN_DEPOSIT_AKT,
        vec![Source::Balance as i32],
    )
    .await
    .unwrap();
    let akt_after_deposit = balance_of(&world, &bob, "uakt");
    assert!(akt_before - akt_after_deposit >= MIN_DEPOSIT_AKT);
    let market = world.market.clone();
    let of = hosting_account(1).to_string();
    world.node.on_end_block(move |_height, bank| {
        let _ = market.run_out_escrow(bank, &of, 5);
    });
    next_blocks(&world, 1);

    assert_eq!(
        balance_of(&world, &provider, "uact") - before,
        100,
        "the provider is paid all the account held"
    );
    assert_eq!(
        balance_of(&world, &bob, "uakt"),
        akt_after_deposit + MIN_DEPOSIT_AKT,
        "the third party's `uakt` is refunded"
    );
    assert_eq!(
        balance_of(&world, &hosting_account(1), "uakt"),
        1_000_000,
        "and the owner's"
    );
}

#[scenario]
async fn a_deposit_into_an_account_stored_as_overdrawn_pays_its_debt_refunds_the_rest_and_closes_it()
 {
    let (world, signer) = funded();
    world.market.set_min_deposit(100);
    let provider = address_of("provider-b");
    let before = balance_of(&world, &provider, "uact");
    leased(&world, &signer, 5, 100).await;
    let market = world.market.clone();
    let of = hosting_account(1).to_string();
    world.node.on_end_block(move |_height, bank| {
        let _ = market.run_out_escrow(bank, &of, 5);
    });
    next_blocks(&world, 1);
    assert_eq!(balance_of(&world, &provider, "uact") - before, 100);
    let hosting = balance_of(&world, &hosting_account(1), "uact");

    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&deposit_into(5, 1_000))],
    )
    .await
    .unwrap();

    // The account owes what the lease drew in the first block its draw was more than the 100
    // `uact` the account held: 13 blocks draw 104, so it owes 4, and the new entry pays them to
    // the provider and what is left goes back.
    assert_eq!(balance_of(&world, &provider, "uact") - before, 104);
    assert_eq!(balance_of(&world, &hosting_account(1), "uact"), hosting - 4);
    let account = escrow_shown(&world, &signer, 5).await.unwrap();
    assert_eq!(
        account.state,
        aura_chain_sdk::aura::escrow::types::v1::State::Closed as i32
    );
    assert!(account.deposits.is_empty());
}

#[scenario]
async fn an_account_deposit_checks_its_account_then_its_sources_and_balance_and_names_the_chains_code()
 {
    let (world, signer) = funded();
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    let with = |sources: Vec<i32>, dseq: u64, amount: u128| {
        let mut message = deposit_into(dseq, amount);
        message.deposit.as_mut().unwrap().sources = sources;
        message
    };
    let code_of = |message| {
        let (world, signer) = (&world, &signer);
        async move {
            let (codespace, code, _) =
                refusal(hosted(world, signer, "alice", 1, vec![any_of(&message)]).await);
            (codespace, code)
        }
    };

    assert_eq!(
        code_of(with(vec![], 5, 1_000)).await,
        ("aura".to_owned(), 4),
        "no source: invalid deposit source"
    );
    assert_eq!(
        code_of(with(
            vec![Source::Balance as i32, Source::Balance as i32],
            5,
            1_000
        ))
        .await,
        ("aura".to_owned(), 4),
        "a source twice"
    );
    assert_eq!(
        code_of(with(vec![Source::Grant as i32], 5, 1_000)).await,
        ("market".to_owned(), 28),
        "no grant gives anything: the balance of the sources is short"
    );
    assert_eq!(
        code_of(with(vec![Source::Balance as i32], 5, 1_000_000_000)).await,
        ("market".to_owned(), 28),
        "a balance that does not cover it"
    );
    // The account is read first (`AuthorizeDeposits` reads it for its owner and funds): a missing
    // one is reported before the balance is.
    assert_eq!(
        code_of(with(vec![Source::Balance as i32], 6, 1_000_000_000)).await,
        ("escrow".to_owned(), 3)
    );
    assert_eq!(
        code_of(with(vec![Source::Balance as i32], 6, 1_000)).await,
        ("escrow".to_owned(), 3)
    );
}

// Step 14b-2: the escrow cut (aura-node aed68a15): which entries an escrow takes and how they merge.

/// The accounts that deposit as third parties, with `uact` and `uakt` and the fee.
fn third_parties(world: &ExampleWorld, labels: &[&str]) {
    for (index, label) in labels.iter().enumerate() {
        world.node.set_account(
            &address_of(label),
            x_ports_substitute::chain_node::NodeAccount::base(
                70 + u64::try_from(index).unwrap(),
                0,
                vec![
                    ("uact".to_owned(), 100_000_000),
                    ("uakt".to_owned(), 10_000_000),
                ],
            ),
        );
    }
}

/// `MsgAccountDeposit` of `amount` `denom` into the escrow of the deployment `dseq`, signed by the
/// test key `by`, that is a third party of the hosting account.
async fn deposit_by(
    world: &ExampleWorld,
    signer: &std::rc::Rc<x_ports_substitute::SubstituteSigner>,
    by: &str,
    dseq: u64,
    denom: &str,
    amount: u128,
    sources: Vec<i32>,
) -> Result<x_ports::chain::Submitted, x_ports::chain::ChainError> {
    let mut message = deposit_into(dseq, amount);
    message.signer = address_of(by).to_string();
    message.deposit = Some(Deposit {
        amount: Some(common::coin(denom, amount)),
        sources,
    });

    common::send(
        world,
        signer,
        by,
        vec![x_ports::chain::TxMessage::of(&message)],
    )
    .await
}

/// The hosting account of the identity 1 holds `uact` and `uakt`, and nothing else.
fn hosting_holds(world: &ExampleWorld, uact: u128, uakt: u128) {
    world.node.set_account(
        &hosting_account(1),
        x_ports_substitute::chain_node::NodeAccount::base(
            901,
            0,
            vec![("uact".to_owned(), uact), ("uakt".to_owned(), uakt)],
        ),
    );
}

/// `MsgAccountDeposit` of `amount` `denom` by the owner, the hosting account, from its balance.
async fn deposit_of(
    world: &ExampleWorld,
    signer: &std::rc::Rc<x_ports_substitute::SubstituteSigner>,
    dseq: u64,
    denom: &str,
    amount: u128,
) {
    let mut message = deposit_into(dseq, amount);
    message.deposit.as_mut().unwrap().amount = Some(common::coin(denom, amount));
    hosted(world, signer, "alice", 1, vec![any_of(&message)])
        .await
        .unwrap();
}

/// The entries of the escrow of the deployment `dseq`: depositor, source, denomination and whole
/// units.
async fn entries_of(
    world: &ExampleWorld,
    signer: &std::rc::Rc<x_ports_substitute::SubstituteSigner>,
    dseq: u64,
) -> Vec<(String, i32, String, String)> {
    let atoms = 1_000_000_000_000_000_000_u128;

    escrow_shown(world, signer, dseq)
        .await
        .unwrap()
        .deposits
        .iter()
        .map(|entry| {
            let balance = entry.balance.clone().unwrap();
            (
                entry.owner.clone(),
                entry.source,
                balance.denom,
                (balance.amount.parse::<u128>().unwrap() / atoms).to_string(),
            )
        })
        .collect()
}

#[scenario]
async fn the_owners_uact_and_uakt_deposits_are_one_entry_each_and_no_other_denomination_is_taken() {
    let (world, signer) = funded();
    world.node.set_account(
        &hosting_account(1),
        x_ports_substitute::chain_node::NodeAccount::base(
            901,
            0,
            vec![
                ("uact".to_owned(), 20_000_000),
                ("uakt".to_owned(), 5_000_000),
                ("ibc/AB".to_owned(), 5_000_000),
            ],
        ),
    );
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    let owner = hosting_account(1).to_string();
    let balance = Source::Balance as i32;

    let mut akt = deposit_into(5, 300);
    akt.deposit.as_mut().unwrap().amount = Some(common::coin("uakt", 300));
    let mut more_akt = deposit_into(5, 200);
    more_akt.deposit.as_mut().unwrap().amount = Some(common::coin("uakt", 200));
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![
            any_of(&akt),
            any_of(&deposit_into(5, 1_000)),
            any_of(&more_akt),
        ],
    )
    .await
    .unwrap();

    assert_eq!(
        entries_of(&world, &signer, 5).await,
        [
            (
                owner.clone(),
                balance,
                "uact".to_owned(),
                (MIN_DEPOSIT + 1_000).to_string()
            ),
            (owner.clone(), balance, "uakt".to_owned(), "500".to_owned()),
        ],
        "one entry for each denomination, in the order each came"
    );
    let mut foreign = deposit_into(5, 1);
    foreign.deposit.as_mut().unwrap().amount = Some(common::coin("ibc/AB", 1));
    let (codespace, code, log) =
        refusal(hosted(&world, &signer, "alice", 1, vec![any_of(&foreign)]).await);
    assert_eq!((codespace.as_str(), code), ("escrow", 16), "{log}");
    assert!(log.contains("MinDeposits"), "{log}");
}

#[scenario]
async fn a_third_party_deposits_from_its_balance_in_a_held_denomination_at_least_the_minimum_merged_per_depositor()
 {
    let (world, signer) = funded();
    third_parties(&world, &["bob"]);
    world.market.set_min_deposit(100);
    hosted(&world, &signer, "alice", 1, vec![any_of(&creation(5, 100))])
        .await
        .unwrap();
    let bob = address_of("bob");
    let balance = Source::Balance as i32;
    let grant = Source::Grant as i32;
    let refused = |outcome| {
        let (codespace, code, log) = refusal(outcome);
        assert_eq!((codespace.as_str(), code), ("escrow", 16), "{log}");
        log
    };

    let below = deposit_by(&world, &signer, "bob", 5, "uact", 99, vec![balance]).await;
    assert!(refused(below).contains("below the minimum"));
    let not_held = deposit_by(&world, &signer, "bob", 5, "uakt", 1_000, vec![balance]).await;
    assert!(refused(not_held).contains("holds no uakt"));
    let by_grant = deposit_by(&world, &signer, "bob", 5, "uact", 1_000, vec![grant]).await;
    assert!(refused(by_grant).contains("balance alone"));
    // The order of the checks, told by the text of the refusal, whose code is one: the
    // denomination of `MinDeposits` first, then the sources, then the denomination the account
    // holds, then the minimum.
    let foreign_by_grant = deposit_by(&world, &signer, "bob", 5, "ibc/AB", 1, vec![grant]).await;
    assert!(refused(foreign_by_grant).contains("MinDeposits"));
    let unheld_by_grant = deposit_by(&world, &signer, "bob", 5, "uakt", 1, vec![grant]).await;
    assert!(refused(unheld_by_grant).contains("balance alone"));
    let unheld_and_small = deposit_by(&world, &signer, "bob", 5, "uakt", 1, vec![balance]).await;
    assert!(refused(unheld_and_small).contains("holds no uakt"));
    let both = deposit_by(
        &world,
        &signer,
        "bob",
        5,
        "uact",
        1_000,
        vec![balance, grant],
    )
    .await;
    assert!(refused(both).contains("balance alone"));
    assert_eq!(
        entries_of(&world, &signer, 5).await.len(),
        1,
        "nothing was taken"
    );

    deposit_by(&world, &signer, "bob", 5, "uact", 100, vec![balance])
        .await
        .unwrap();
    deposit_by(&world, &signer, "bob", 5, "uact", 250, vec![balance])
        .await
        .unwrap();

    let entries = entries_of(&world, &signer, 5).await;
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(
        entries[1],
        (
            bob.to_string(),
            balance,
            "uact".to_owned(),
            "350".to_owned()
        ),
        "bob's two deposits are one entry"
    );
    assert_eq!(balance_of(&world, &bob, "uact"), 100_000_000 - 350);
}

/// The genesis of `aed68a15` takes `DefaultParams` of the deployment module of the SDK
/// (`x/deployment/genesis.go`), whose `MinDeposits` are 500 000 `uakt` and 500 000 `uact`, in that
/// order; the localnet of aura-ax overrides neither.
#[scenario]
async fn the_least_deposit_of_a_deployment_is_500000_in_uact_and_in_uakt_as_the_genesis_gives_it() {
    use aura_chain_sdk::aura::deployment::v1beta4::QueryParamsRequest;
    use x_ports::chain::deployment::PARAMS;

    let (world, signer) = funded();

    let params = ask(&world, &signer, PARAMS, QueryParamsRequest {})
        .await
        .unwrap()
        .params
        .unwrap();

    let minimums: Vec<(String, String)> = params
        .min_deposits
        .iter()
        .map(|coin| (coin.denom.clone(), coin.amount.clone()))
        .collect();
    assert_eq!(
        minimums,
        [
            ("uakt".to_owned(), "500000".to_owned()),
            ("uact".to_owned(), "500000".to_owned())
        ]
    );
    assert_eq!((MIN_DEPOSIT, MIN_DEPOSIT_AKT), (500_000, 500_000));
    // The deployment itself takes no less than the minimum in `uact`.
    let refused = hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, 499_999))],
    )
    .await;
    assert_eq!(refusal(refused).1, 20, "Deposit too low");
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, 500_000))],
    )
    .await
    .unwrap();
}

#[scenario]
async fn a_third_party_deposit_follows_the_minimum_of_its_own_denomination() {
    let (world, signer) = funded();
    third_parties(&world, &["bob"]);
    hosting_holds(&world, 20_000_000, 1_000_000);
    // The two minimums differ, so that a deposit measured by the other denomination's is told.
    world.market.set_min_deposit(700_000);
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, 700_000))],
    )
    .await
    .unwrap();
    deposit_of(&world, &signer, 5, "uakt", 1).await;
    let balance = vec![Source::Balance as i32];

    let (codespace, code, log) =
        refusal(deposit_by(&world, &signer, "bob", 5, "uakt", 499_999, balance.clone()).await);
    assert_eq!((codespace.as_str(), code), ("escrow", 16), "{log}");
    assert!(log.contains("below the minimum 500000uakt"), "{log}");
    let (codespace, code, log) =
        refusal(deposit_by(&world, &signer, "bob", 5, "uact", 699_999, balance.clone()).await);
    assert_eq!((codespace.as_str(), code), ("escrow", 16), "{log}");
    assert!(log.contains("below the minimum 700000uact"), "{log}");
    assert_eq!(entries_of(&world, &signer, 5).await.len(), 2, "no entry");

    deposit_by(&world, &signer, "bob", 5, "uakt", 500_000, balance.clone())
        .await
        .unwrap();
    deposit_by(&world, &signer, "bob", 5, "uact", 700_000, balance)
        .await
        .unwrap();

    let entries = entries_of(&world, &signer, 5).await;
    assert_eq!(entries.len(), 4, "{entries:?}");
    assert_eq!(entries[2].2, "uakt");
    assert_eq!(entries[2].3, "500000");
    assert_eq!(entries[3].2, "uact");
    assert_eq!(entries[3].3, "700000");
}

#[scenario]
async fn an_escrow_takes_sixteen_entries_beside_the_owners_balance_entries_and_the_owner_can_still_top_up()
 {
    let (world, _) = funded();
    let signer = std::rc::Rc::new(x_ports_substitute::SubstituteSigner::with_keys(&[
        "alice", "bob", "carol",
    ]));
    third_parties(&world, &["bob", "carol"]);
    world.market.set_min_deposit(100);
    hosted(&world, &signer, "alice", 1, vec![any_of(&creation(5, 100))])
        .await
        .unwrap();
    let balance = Source::Balance as i32;
    deposit_by(&world, &signer, "bob", 5, "uact", 100, vec![balance])
        .await
        .unwrap();
    // Fifteen entries of the owner's own grants (K-59): with bob's they are 16.
    let held = world.market.deployments();
    for granter in 0..15 {
        world.market.deposit_entry(
            &held[0].owner,
            held[0].dseq,
            x_ports_substitute::escrow::EscrowEntry::of(
                &format!("aura1granter{granter}"),
                Source::Grant,
                "uact",
                1,
                9,
            ),
        );
    }
    assert_eq!(entries_of(&world, &signer, 5).await.len(), 17);

    // A new depositor would be the 17th beside the owner's: refused.
    let refused =
        refusal(deposit_by(&world, &signer, "carol", 5, "uact", 100, vec![balance]).await);
    assert_eq!(
        (refused.0.as_str(), refused.1),
        ("escrow", 16),
        "{}",
        refused.2
    );
    assert!(refused.2.contains("MaxDepositEntries"), "{}", refused.2);
    assert_eq!(
        balance_of(&world, &address_of("carol"), "uact"),
        100_000_000,
        "no coin moved"
    );
    // The depositor that holds one merges into it, and the owner tops up its own entries.
    deposit_by(&world, &signer, "bob", 5, "uact", 100, vec![balance])
        .await
        .unwrap();
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&deposit_into(5, 1_000))],
    )
    .await
    .unwrap();
    // The owner's balance entry in a denomination it did not hold is outside the cap too.
    let mut akt = deposit_into(5, 7);
    akt.deposit.as_mut().unwrap().amount = Some(common::coin("uakt", 7));
    common::fund_hosting(&world, 1, "uakt", 100);
    hosted(&world, &signer, "alice", 1, vec![any_of(&akt)])
        .await
        .unwrap();

    let entries = entries_of(&world, &signer, 5).await;
    assert_eq!(entries.len(), 18, "{entries:?}");
    assert_eq!(entries[1].3, "200", "bob's entry merged");
}

#[scenario]
async fn a_grant_entry_of_a_granter_merges_per_granter_and_comes_back_to_that_granter() {
    let (world, signer) = funded();
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&creation(5, MIN_DEPOSIT))],
    )
    .await
    .unwrap();
    let held = world.market.deployments();
    let granter = address_of("bob");
    let before = balance_of(&world, &granter, "uact");
    for amount in [40, 2] {
        world.market.deposit_entry(
            &held[0].owner,
            held[0].dseq,
            x_ports_substitute::escrow::EscrowEntry::of(
                granter.as_str(),
                Source::Grant,
                "uact",
                amount,
                9,
            ),
        );
    }

    let entries = entries_of(&world, &signer, 5).await;
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(entries[1].3, "42");
    close_deployment(&world, &signer, 5).await;
    assert_eq!(balance_of(&world, &granter, "uact") - before, 42);
}

// Step 14b-3: a provider's withdraw of its lease (`MsgWithdrawLease`), which settles the escrow.

/// Runs a withdraw of the lease at the deployment `dseq` by `provider-b` at the end of the next
/// block.
fn withdraw_at_next_block(world: &ExampleWorld, dseq: u64) {
    let market = world.market.clone();
    let provider = address_of("provider-b");
    let of = hosting_account(1).to_string();
    let done = std::cell::Cell::new(false);
    world.node.on_end_block(move |_height, bank| {
        if !done.replace(true) {
            market.withdraw_lease(bank, &provider, &of, dseq).unwrap();
        }
    });
    next_blocks(world, 1);
}

#[scenario]
async fn a_withdraw_pays_the_provider_what_the_lease_has_drawn_and_settles_the_account() {
    let (world, signer) = funded();
    let provider = address_of("provider-b");
    let before = balance_of(&world, &provider, "uact");
    leased(&world, &signer, 5, MIN_DEPOSIT).await;
    let settled_before = escrow_shown(&world, &signer, 5).await.unwrap().settled_at;
    next_blocks(&world, 10);

    withdraw_at_next_block(&world, 5);

    let account = escrow_shown(&world, &signer, 5).await.unwrap();
    let blocks = u128::try_from(account.settled_at - settled_before).unwrap();
    assert!(
        blocks >= 11,
        "the withdraw settled to its own block: {blocks}"
    );
    assert_eq!(balance_of(&world, &provider, "uact") - before, 8 * blocks);
    assert_eq!(
        account.state,
        aura_chain_sdk::aura::escrow::types::v1::State::Open as i32
    );
    let funds: u128 = account.funds[0].amount.parse().unwrap();
    assert_eq!(
        funds,
        (MIN_DEPOSIT - 8 * blocks) * 1_000_000_000_000_000_000
    );
}

#[scenario]
async fn a_withdraw_of_an_escrow_the_lease_drained_overdraws_it_and_closes_the_deployment() {
    let (world, signer) = funded();
    world.market.set_min_deposit(100);
    let provider = address_of("provider-b");
    let before = balance_of(&world, &provider, "uact");
    leased(&world, &signer, 5, 100).await;
    // 8 `uact` a block draw 100 in 13 blocks, and nothing settled the account.
    next_blocks(&world, 20);
    let hosting = balance_of(&world, &hosting_account(1), "uact");

    withdraw_at_next_block(&world, 5);

    assert_eq!(
        balance_of(&world, &provider, "uact") - before,
        100,
        "all it held"
    );
    assert_eq!(
        balance_of(&world, &hosting_account(1), "uact"),
        hosting,
        "nothing back"
    );
    let account = escrow_shown(&world, &signer, 5).await.unwrap();
    assert_eq!(
        account.state,
        aura_chain_sdk::aura::escrow::types::v1::State::Overdrawn as i32
    );
    let deployment = world
        .market
        .deployments()
        .into_iter()
        .find(|d| d.dseq == 5)
        .unwrap();
    assert!(
        !deployment.open,
        "the chain closes the deployment of an overdrawn account"
    );
    let lease = lease_state_of(&world, &signer, 5).await;
    assert_eq!(lease, lease::State::InsufficientFunds as i32);
}

#[scenario]
async fn a_deposit_before_the_withdraw_saves_an_escrow_stored_as_open_that_ran_dry() {
    let (world, signer) = funded();
    world.market.set_min_deposit(100);
    leased(&world, &signer, 5, 100).await;
    next_blocks(&world, 20);
    // An account stored as open takes the entry and settles nothing.
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&deposit_into(5, 1_000))],
    )
    .await
    .unwrap();

    withdraw_at_next_block(&world, 5);

    let account = escrow_shown(&world, &signer, 5).await.unwrap();
    assert_eq!(
        account.state,
        aura_chain_sdk::aura::escrow::types::v1::State::Open as i32
    );
    assert!(
        world
            .market
            .deployments()
            .into_iter()
            .find(|d| d.dseq == 5)
            .unwrap()
            .open
    );
}

#[scenario]
async fn a_withdraw_of_a_lease_that_is_not_there_or_is_closed_is_refused() {
    let (world, signer) = funded();
    leased(&world, &signer, 5, MIN_DEPOSIT).await;
    let hosting = hosting_account(1).to_string();
    let market = world.market.clone();
    let provider = address_of("provider-b");
    let result = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let seen = result.clone();
    world.node.on_end_block(move |_height, bank| {
        let codes = |refused: Result<(), x_ports_substitute::chain_node::NodeRefusal>| {
            refused.err().map(|error| format!("{error:?}"))
        };
        seen.borrow_mut()
            .push(codes(market.withdraw_lease(bank, &provider, &hosting, 99)));
    });
    next_blocks(&world, 1);
    let refused = result.borrow()[0].clone().unwrap();
    assert!(refused.contains("unknown lease"), "{refused}");

    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&MsgCloseDeployment {
            id: creation(5, 0).id,
        })],
    )
    .await
    .unwrap();
    let market = world.market.clone();
    let provider = address_of("provider-b");
    let hosting = hosting_account(1).to_string();
    let seen = result.clone();
    world.node.on_end_block(move |_height, bank| {
        seen.borrow_mut().push(
            market
                .withdraw_lease(bank, &provider, &hosting, 5)
                .err()
                .map(|e| format!("{e:?}")),
        );
    });
    next_blocks(&world, 1);
    let closed = result.borrow().last().cloned().flatten().unwrap();
    assert!(closed.contains("not active"), "{closed}");
}

async fn lease_state_of(
    world: &ExampleWorld,
    signer: &std::rc::Rc<x_ports_substitute::SubstituteSigner>,
    dseq: u64,
) -> i32 {
    ask(
        world,
        signer,
        LEASES,
        QueryLeasesRequest {
            filters: Some(LeaseFilters {
                owner: hosting_account(1).to_string(),
                dseq,
                ..Default::default()
            }),
            pagination: None,
        },
    )
    .await
    .unwrap()
    .leases[0]
        .lease
        .clone()
        .unwrap()
        .state
}

// Fix round of step 14b-3: what a withdraw leaves, and what a provider's close of an overdrawing
// escrow leaves for a later deposit.

/// Runs a withdraw of the lease at the deployment `dseq` by `provider-b` at the end of the next
/// block and gives the refusal it met, `None` when it went through.
fn withdraw_result_at_next_block(world: &ExampleWorld, dseq: u64) -> Option<String> {
    let market = world.market.clone();
    let provider = address_of("provider-b");
    let of = hosting_account(1).to_string();
    let result = std::rc::Rc::new(std::cell::RefCell::new(None));
    let seen = result.clone();
    let done = std::cell::Cell::new(false);
    world.node.on_end_block(move |_height, bank| {
        if !done.replace(true) {
            *seen.borrow_mut() = market
                .withdraw_lease(bank, &provider, &of, dseq)
                .err()
                .map(|error| format!("{error:?}"));
        }
    });
    next_blocks(world, 1);

    result.borrow().clone()
}

#[scenario]
async fn a_withdraw_of_a_lease_the_chain_closed_for_funds_is_a_payment_closed_not_a_missing_deployment()
 {
    let (world, signer) = funded();
    world.market.set_min_deposit(100);
    leased(&world, &signer, 5, 100).await;
    next_blocks(&world, 20);
    withdraw_at_next_block(&world, 5);
    assert_eq!(
        lease_state_of(&world, &signer, 5).await,
        lease::State::InsufficientFunds as i32
    );

    // The lease is not closed but the account is overdrawn, so its payment is not open:
    // `ErrPaymentClosed` of `x/escrow`, as `PaymentWithdraw` answers.
    let refused = withdraw_result_at_next_block(&world, 5).expect("the withdraw is refused");

    assert!(refused.contains("payment closed"), "{refused}");
}

#[scenario]
async fn a_withdraw_that_overdraws_gives_back_every_entry_to_its_depositor() {
    let (world, signer) = funded();
    world.market.set_min_deposit(100);
    leased(&world, &signer, 5, 100).await;
    let held = world.market.deployments();
    // An entry of the owner in `uakt` and a grant's of bob in `uakt` pay no lease, and come back
    // when the settlement overdraws the account.
    for (owner, source, amount) in [
        (hosting_account(1).to_string(), Source::Balance, 7),
        (address_of("bob").to_string(), Source::Grant, 5),
    ] {
        world.market.deposit_entry(
            &held[0].owner,
            held[0].dseq,
            x_ports_substitute::escrow::EscrowEntry::of(&owner, source, "uakt", amount, 9),
        );
    }
    let owner_before = balance_of(&world, &hosting_account(1), "uakt");
    let bob_before = balance_of(&world, &address_of("bob"), "uakt");
    next_blocks(&world, 20);

    withdraw_at_next_block(&world, 5);

    assert_eq!(
        balance_of(&world, &hosting_account(1), "uakt") - owner_before,
        7
    );
    assert_eq!(
        balance_of(&world, &address_of("bob"), "uakt") - bob_before,
        5
    );
    assert_eq!(entries_of(&world, &signer, 5).await, vec![]);
}

#[scenario]
async fn a_deposit_after_the_providers_close_of_an_escrow_its_settlement_overdrew_pays_the_provider_the_debt()
 {
    use aura_chain_sdk::aura::market::v1::LeaseClosedReason;
    use aura_chain_sdk::aura::market::v1beta5::{MsgCloseBid, MsgLeaseStartReclaim};
    use x_ports::chain::TxMessage;

    let (world, _) = funded();
    let signer = std::rc::Rc::new(x_ports_substitute::SubstituteSigner::with_keys(&[
        "alice",
        "provider-b",
    ]));
    world.market.set_min_deposit(100);
    let provider = x_ports_substitute::signer::substitute_public_key("provider-b").address();
    world.node.set_account(
        &provider,
        x_ports_substitute::chain_node::NodeAccount::base(
            60,
            0,
            vec![("uact".to_owned(), 1_000), ("uakt".to_owned(), 10_000_000)],
        ),
    );
    leased(&world, &signer, 5, 100).await;
    let started = escrow_shown(&world, &signer, 5).await.unwrap().settled_at;
    // The lease draws 8 `uact` a block: the 100 are gone in 13 blocks, and nothing settles them.
    next_blocks(&world, 20);
    let owner = hosting_account(1).to_string();
    let send = |message: TxMessage| common::send(&world, &signer, "provider-b", vec![message]);
    send(TxMessage::of(&MsgLeaseStartReclaim {
        id: Some(LeaseId {
            owner: owner.clone(),
            dseq: 5,
            gseq: 1,
            oseq: 1,
            provider: address("provider-b"),
            bseq: 0,
        }),
        reason: LeaseClosedReason::Unspecified as i32,
    }))
    .await
    .unwrap();
    let deadline = ask(
        &world,
        &signer,
        LEASES,
        QueryLeasesRequest {
            filters: Some(LeaseFilters {
                owner: owner.clone(),
                dseq: 5,
                state: "reclaiming".to_owned(),
                ..Default::default()
            }),
            pagination: None,
        },
    )
    .await
    .unwrap()
    .leases[0]
        .lease
        .clone()
        .unwrap()
        .reclamation
        .unwrap()
        .deadline;
    world.node.commit_block_at(x_ports::clock::UnixTime {
        seconds: deadline - 1,
        nanoseconds: 0,
    });
    let before = balance_of(&world, &provider, "uact");
    send(TxMessage::of(&MsgCloseBid {
        id: Some(bid_of(5, "provider-b")),
        reason: LeaseClosedReason::Unspecified as i32,
    }))
    .await
    .unwrap();

    // The close settled to its block: the provider got the 100 the escrow held, and the account
    // is overdrawn by the rest of what the lease drew.
    let account = escrow_shown(&world, &signer, 5).await.unwrap();
    assert_eq!(
        account.state,
        aura_chain_sdk::aura::escrow::types::v1::State::Overdrawn as i32
    );
    assert_eq!(balance_of(&world, &provider, "uact") - before, 100);
    let debt = 8 * u128::try_from(account.settled_at - started).unwrap() - 100;
    assert!(debt > 0);
    assert_eq!(
        account.funds[0].amount,
        format!("-{}", debt * 1_000_000_000_000_000_000)
    );
    let hosting = balance_of(&world, &hosting_account(1), "uact");

    // The owner pays more than the debt: the provider is paid the debt exactly, and the rest goes
    // back to the owner.
    let paid = debt + 1_000;
    hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&deposit_into(5, paid))],
    )
    .await
    .unwrap();

    assert_eq!(balance_of(&world, &provider, "uact") - before, 100 + debt);
    assert_eq!(
        hosting - balance_of(&world, &hosting_account(1), "uact"),
        debt
    );
}

/// A hook of the node's end of block that runs the escrow of the deployment 5 out, in a world
/// whose lease draws `price` `uact` a block (the scripted bid of `provider-b`, with a fraction of
/// a `uact` in atoms of 18 places) and whose escrow holds `held` `uact`. Returns the world, the
/// signer and what the account owes after it, as the query shows it: the negative funds in `uact`.
async fn ran_out(
    price: u128,
    fraction: u128,
    held: u128,
) -> (
    ExampleWorld,
    std::rc::Rc<x_ports_substitute::SubstituteSigner>,
    i128,
) {
    let (world, signer) = funded();
    world.market.set_min_deposit(50);
    world.market.script_bid(
        &address_of("provider-b"),
        ScriptedBid {
            price,
            window: Some(Duration::from_secs(7 * 24 * 60 * 60)),
            fraction,
            after_blocks: Some(1),
        },
    );
    leased(&world, &signer, 5, held).await;
    let market = world.market.clone();
    let of = hosting_account(1).to_string();
    world.node.on_end_block(move |_height, bank| {
        let _ = market.run_out_escrow(bank, &of, 5);
    });
    next_blocks(&world, 1);
    let account = escrow_shown(&world, &signer, 5).await.unwrap();
    let funds = account
        .funds
        .iter()
        .find(|funds| funds.denom == "uact")
        .map(|funds| funds.amount.parse::<i128>().unwrap())
        .unwrap();

    (world, signer, funds)
}

/// The run-out hook stands for the settlement that finds the escrow short: the lease draws every
/// block until the first one whose draw (`TruncateDec` of the rate times the blocks, whole `uact`)
/// is more than the account holds, the provider is paid all the account held, and the account
/// owes the rest of that draw. The chain's debt is what the settlement found, and it grows with
/// every block it comes late; the hook has no such time, so it leaves the least debt a settlement
/// can find.
#[scenario]
async fn the_escrow_that_runs_out_owes_the_draw_of_the_first_block_it_could_not_pay_for() {
    let atoms = 1_000_000_000_000_000_000_i128;
    // 8 `uact` a block: 100 held is paid by 12 blocks and short at the 13th, which draws 104.
    for (held, owed) in [(100, 4), (96, 8), (99, 5), (101, 3)] {
        let (_, _, funds) = ran_out(8, 0, held).await;

        assert_eq!(funds, -owed * atoms, "held {held}");
    }
    // 1 and a third of a `uact` a block: the draw is whole `uact`, and 100 is short at the 76th
    // block, which draws TruncateDec(101.33..) = 101.
    let (_, _, funds) = ran_out(1, 333_333_333_333_333_333, 100).await;
    assert_eq!(funds, -atoms);
}

/// `PaymentCreate` settles the account first, and refuses one the chain stored as closed
/// (`ErrAccountClosed`) or overdrawn (`ErrAccountOverdrawn`): the lease is not made, and the
/// order stays open.
#[scenario]
async fn a_lease_on_an_account_stored_as_closed_or_overdrawn_is_refused_and_makes_no_lease() {
    use x_ports_substitute::escrow::EscrowState;

    for (state, number) in [(EscrowState::Overdrawn, 4), (EscrowState::Closed, 2)] {
        let (world, signer) = funded();
        hosted(
            &world,
            &signer,
            "alice",
            1,
            vec![any_of(&creation(5, MIN_DEPOSIT))],
        )
        .await
        .unwrap();
        next_blocks(&world, 1);
        world
            .market
            .script_escrow_state(&hosting_account(1).to_string(), 5, state);

        let refused = hosted(
            &world,
            &signer,
            "alice",
            1,
            vec![any_of(&MsgCreateLease {
                bid_id: Some(bid_of(5, "provider-b")),
            })],
        )
        .await;

        let (codespace, code, _) = refusal(refused);
        assert_eq!((codespace.as_str(), code), ("escrow", number), "{state:?}");
        assert!(world.market.leases().is_empty(), "{state:?}");
    }
}
