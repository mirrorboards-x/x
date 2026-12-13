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
use aura_chain_sdk::aura::deployment::v1::{DeploymentId, DeploymentReclamation};
use aura_chain_sdk::aura::deployment::v1beta4::{
    GroupSpec, MsgCloseDeployment, MsgCreateDeployment, ResourceUnit,
};
use aura_chain_sdk::aura::market::v1::BidId;
use aura_chain_sdk::aura::market::v1beta5::{BidFilters, MsgCreateLease, QueryBidsRequest, bid};
use aura_chain_sdk::cosmos::base::v1beta1::DecCoin;
use pbjson_types::Duration as ChainDuration;
use x_ports::chain::identity::hosting_account;
use x_ports::chain::market::BIDS;
use x_ports_substitute::ExampleWorld;
use x_ports_substitute::market::{MIN_DEPOSIT, ScriptedBid};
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
        (held[0].dseq, held[0].escrow, held[0].open),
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
    assert_eq!(balance_of(&world, &hosting_account(1), "uact"), 20_000_000);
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
    assert_eq!(providers.map(held), [1_000, 1_000, 1_000]);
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
