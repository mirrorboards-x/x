//! The replicas of the `xs3` module on the substitute node, as the keeper of `aura-node-modules`
//! has them: `MsgDeclareReplica` through the hosting account binds the lease of a replica
//! deployment to a bucket as a replica LEARNING and takes its reserve, the XS3 server of the
//! provider confirms it (`MsgConfirmReplica`, scripted) after the blocks its script says or
//! never, and `MsgUpdateBucket` sets a primary that is a replica LEARNING or VOTING in the mode
//! SYNC. Natively and as WASM: `bin/test-scenarios.sh framework/x-ports-substitute replicas`.

mod common;

use std::rc::Rc;

use aura_chain_sdk::aura::base::attributes::v1::{Attribute, PlacementRequirements};
use aura_chain_sdk::aura::base::deposit::v1::Source;
use aura_chain_sdk::aura::base::resources::v1beta4::{
    Cpu, Gpu, Memory, ResourceValue, Resources, Storage,
};
use aura_chain_sdk::aura::deployment::v1::{DeploymentId, DeploymentReclamation};
use aura_chain_sdk::aura::deployment::v1beta4::{GroupSpec, MsgCreateDeployment, ResourceUnit};
use aura_chain_sdk::aura::identity::v1::MsgHostingExec;
use aura_chain_sdk::aura::market::v1::BidId;
use aura_chain_sdk::aura::market::v1beta5::MsgCreateLease;
use aura_chain_sdk::aura::xs3::v1::{
    LeaseId, MsgDeclareReplica, MsgSuspendReplica, MsgUpdateBucket, QueryBucketByLeaseRequest,
    QueryOrganizationFundsRequest, QueryReplicasRequest, Replica, ReplicaMode, ReplicaState,
};
use aura_chain_sdk::cosmos::base::v1beta1::DecCoin;
use pbjson_types::Duration as ChainDuration;
use x_ports::chain::identity::hosting_account;
use x_ports::chain::xs3::{BUCKET_BY_LEASE, ORGANIZATION_FUNDS, REPLICAS};
use x_ports_substitute::chain_node::NodeAccount;
use x_ports_substitute::market::ScriptedBid;
use x_ports_substitute::{ExampleWorld, SubstituteSigner};
use x_scenario::scenario;

use common::{address, any_of, ask, balance_of, hosted, refusal, world};

/// The hash of XS-8 for the bucket 1, made outside Rust (`printf
/// 'aura/xs3/replica/v1\x00\x00\x00\x00\x00\x00\x00\x01' | shasum -a 256`).
const HASH_OF_BUCKET_1: &str = "235082e15b6faa6513ccd40860b49ccc3c67439bcdf187eb4563387ff42f505a";

/// The grace of the genesis, in blocks: 432000.
const GRACE: u128 = 432_000;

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

/// The group of a replica (XS-12), with the attributes of its volume given.
fn group(requirement: (&str, &str), volume: [(&str, &str); 2], price: u128) -> GroupSpec {
    GroupSpec {
        name: "xs3".to_owned(),
        requirements: Some(PlacementRequirements {
            signed_by: None,
            attributes: vec![attribute(requirement.0, requirement.1)],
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
                    quantity: value(1 << 30),
                    attributes: volume.map(|(key, value)| attribute(key, value)).to_vec(),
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

fn replica_group(price: u128) -> GroupSpec {
    group(
        ("capabilities/aura/xs3", "true"),
        [("class", "xs3"), ("persistent", "true")],
        price,
    )
}

fn deployment(
    dseq: u64,
    hash_hex: &str,
    group: GroupSpec,
    window_days: i64,
) -> MsgCreateDeployment {
    MsgCreateDeployment {
        id: Some(DeploymentId {
            owner: hosting_account(1).to_string(),
            dseq,
        }),
        groups: vec![group],
        hash: hex::decode(hash_hex).unwrap().into(),
        deposit: Some(aura_chain_sdk::aura::base::deposit::v1::Deposit {
            amount: Some(common::coin("uact", 5_000_000)),
            sources: vec![Source::Balance as i32],
        }),
        reclamation: Some(DeploymentReclamation {
            min_window: Some(ChainDuration {
                seconds: window_days * 24 * 60 * 60,
                nanos: 0,
            }),
        }),
    }
}

fn lease_of(dseq: u64, label: &str) -> LeaseId {
    LeaseId {
        owner: hosting_account(1).to_string(),
        dseq,
        gseq: 1,
        oseq: 1,
        provider: address(label),
        bseq: 0,
    }
}

fn next_blocks(world: &ExampleWorld, count: u64) {
    for _ in 0..count {
        let at = world.node.block_time();
        world.node.commit_block_at(x_ports::clock::UnixTime {
            seconds: at.seconds + 1,
            nanoseconds: at.nanoseconds,
        });
    }
}

/// The world with the hosting account of `acme` holding ACT and AKT, and the bucket 1 `logs`.
async fn with_a_bucket() -> (ExampleWorld, Rc<SubstituteSigner>) {
    let (world, signer) = world();
    world.node.set_account(
        &hosting_account(1),
        NodeAccount::base(
            9,
            0,
            vec![
                ("uakt".to_owned(), 10_000_000),
                ("uact".to_owned(), 100_000_000),
            ],
        ),
    );
    let bucket = aura_chain_sdk::aura::xs3::v1::MsgCreateBucket {
        signer: hosting_account(1).to_string(),
        identity_id: 1,
        name: "logs".to_owned(),
        custody: aura_chain_sdk::aura::identity::v1::Custody::Platform as i32,
        require_tee: Some(true),
        min_copies: 1,
        ..Default::default()
    };
    hosted(&world, &signer, "alice", 1, vec![any_of(&bucket)])
        .await
        .unwrap();

    (world, signer)
}

/// A deployment of the hosting account for the bucket 1, a lease of the bid of `label`, and the
/// lease as the module `xs3` writes it.
async fn leased(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    dseq: u64,
    label: &str,
    deployment: MsgCreateDeployment,
) -> LeaseId {
    hosted(world, signer, "alice", 1, vec![any_of(&deployment)])
        .await
        .unwrap();
    next_blocks(world, 1);
    let bid = MsgCreateLease {
        bid_id: Some(BidId {
            owner: hosting_account(1).to_string(),
            dseq,
            gseq: 1,
            oseq: 1,
            provider: address(label),
            bseq: 0,
        }),
    };
    hosted(world, signer, "alice", 1, vec![any_of(&bid)])
        .await
        .unwrap();

    lease_of(dseq, label)
}

fn declaration(lease: LeaseId) -> MsgDeclareReplica {
    MsgDeclareReplica {
        signer: hosting_account(1).to_string(),
        bucket_id: 1,
        lease: Some(lease),
        replaces: Some(LeaseId::default()),
        mode: ReplicaMode::Sync as i32,
    }
}

async fn declare(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    message: MsgDeclareReplica,
) -> Result<(), (String, u32, String)> {
    match hosted(world, signer, "alice", 1, vec![any_of(&message)]).await {
        Ok(_) => Ok(()),
        Err(error) => Err(refusal(Err(error))),
    }
}

async fn replicas(world: &ExampleWorld, signer: &Rc<SubstituteSigner>) -> Vec<Replica> {
    ask(
        world,
        signer,
        REPLICAS,
        QueryReplicasRequest { bucket_id: 1 },
    )
    .await
    .unwrap()
    .replicas
}

/// What `MsgUpdateBucket` of the bucket 1 carries besides the primary: its settings as made.
fn update(primary: LeaseId) -> MsgUpdateBucket {
    MsgUpdateBucket {
        signer: address("alice"),
        bucket_id: 1,
        retention: Some(Default::default()),
        min_copies: 1,
        primary: Some(primary),
        ..Default::default()
    }
}

#[scenario]
async fn a_declaration_binds_the_lease_takes_the_reserve_and_the_providers_server_confirms_it() {
    let (world, signer) = with_a_bucket().await;
    // The server confirms two blocks after the declaring one: the port sees the declaring block
    // in the next, so the replica is still learning when the declaration is answered.
    world.xs3.script_confirmation(
        &x_ports_substitute::signer::substitute_public_key("provider-b").address(),
        Some(2),
    );
    let lease = leased(
        &world,
        &signer,
        5,
        "provider-b",
        deployment(5, HASH_OF_BUCKET_1, replica_group(10), 7),
    )
    .await;
    let before = balance_of(&world, &hosting_account(1), "uact");

    declare(&world, &signer, declaration(lease.clone()))
        .await
        .unwrap();

    // The replica is LEARNING, in the mode SYNC, with the reserve the lease's price (8 uact a
    // block, the bid of provider-b) times the grace, which left the hosting account.
    let held = replicas(&world, &signer).await;
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].lease, Some(lease.clone()));
    assert_eq!(
        (held[0].state, held[0].mode, held[0].voting_since),
        (ReplicaState::Learning as i32, ReplicaMode::Sync as i32, 0)
    );
    assert_eq!(
        held[0].reserve.as_ref().unwrap().amount,
        (8 * GRACE).to_string()
    );
    assert_eq!(
        before - balance_of(&world, &hosting_account(1), "uact"),
        8 * GRACE
    );
    let funds = ask(
        &world,
        &signer,
        ORGANIZATION_FUNDS,
        QueryOrganizationFundsRequest { organization_id: 1 },
    )
    .await
    .unwrap()
    .funds
    .unwrap();
    assert_eq!(funds.reserves[0].amount, (8 * GRACE).to_string());
    let found = ask(
        &world,
        &signer,
        BUCKET_BY_LEASE,
        QueryBucketByLeaseRequest {
            lease: Some(lease.clone()),
        },
    )
    .await
    .unwrap();
    assert_eq!(found.bucket.unwrap().id, 1);

    // The server of the provider confirms two blocks after the declaring one, and no sooner.
    assert_eq!(
        replicas(&world, &signer).await[0].state,
        ReplicaState::Learning as i32
    );
    next_blocks(&world, 1);
    let voting = replicas(&world, &signer).await;
    assert_eq!(voting[0].state, ReplicaState::Voting as i32);
    assert_eq!(
        voting[0].voting_since,
        i64::try_from(world.node.height()).unwrap()
    );
}

#[scenario]
async fn a_server_that_never_confirms_leaves_its_replica_learning() {
    let (world, signer) = with_a_bucket().await;
    world.xs3.script_confirmation(
        &x_ports_substitute::signer::substitute_public_key("provider-a").address(),
        None,
    );
    let lease = leased(
        &world,
        &signer,
        5,
        "provider-a",
        deployment(5, HASH_OF_BUCKET_1, replica_group(10), 7),
    )
    .await;
    declare(&world, &signer, declaration(lease)).await.unwrap();

    next_blocks(&world, 20);

    assert_eq!(
        replicas(&world, &signer).await[0].state,
        ReplicaState::Learning as i32
    );
}

#[scenario]
async fn a_server_confirms_exactly_the_scripted_number_of_blocks_after_the_declaring_block() {
    for after in [1_u64, 2, 3] {
        let (world, signer) = with_a_bucket().await;
        world.xs3.script_confirmation(
            &x_ports_substitute::signer::substitute_public_key("provider-a").address(),
            Some(after),
        );
        let lease = leased(
            &world,
            &signer,
            5,
            "provider-a",
            deployment(5, HASH_OF_BUCKET_1, replica_group(10), 7),
        )
        .await;

        let declared = hosted(
            &world,
            &signer,
            "alice",
            1,
            vec![any_of(&declaration(lease))],
        )
        .await
        .unwrap()
        .height;

        // The transaction is in a block, and the port may have seen it in a later one: at each
        // height the replica votes from the block `after` above the declaring one, and not
        // before.
        for _ in 0..=after {
            let height = world.node.height();
            let held = &replicas(&world, &signer).await[0];
            if height < declared + after {
                assert_eq!(
                    held.state,
                    ReplicaState::Learning as i32,
                    "after {after}: learning at {height}, declared at {declared}"
                );
            } else {
                assert_eq!(
                    held.state,
                    ReplicaState::Voting as i32,
                    "after {after}: voting at {height}, declared at {declared}"
                );
                assert_eq!(
                    held.voting_since,
                    i64::try_from(declared + after).unwrap(),
                    "after {after}: it votes in the block {after} above the declaring one"
                );
            }
            next_blocks(&world, 1);
        }
    }
}

#[scenario]
async fn a_server_scripted_to_confirm_in_the_declaring_block_confirms_in_the_next_one() {
    // The chain cannot confirm a replica in the block that declares it (the confirmation is a
    // message of the provider's server, which sees the declaration in a block), so 0 blocks after
    // the declaration is taken as 1, as a scripted bid's 0 blocks after its order is.
    let (world, signer) = with_a_bucket().await;
    world.xs3.script_confirmation(
        &x_ports_substitute::signer::substitute_public_key("provider-a").address(),
        Some(0),
    );
    let lease = leased(
        &world,
        &signer,
        5,
        "provider-a",
        deployment(5, HASH_OF_BUCKET_1, replica_group(10), 7),
    )
    .await;

    let declared = hosted(
        &world,
        &signer,
        "alice",
        1,
        vec![any_of(&declaration(lease))],
    )
    .await
    .unwrap()
    .height;
    next_blocks(&world, 2);

    let held = &replicas(&world, &signer).await[0];
    assert_eq!(held.state, ReplicaState::Voting as i32);
    assert_eq!(
        held.voting_since,
        i64::try_from(declared + 1).unwrap(),
        "it votes in the block after the declaring one, not in it"
    );
}

#[scenario]
async fn a_declaration_the_keeper_refuses_is_refused_with_its_code_and_takes_nothing() {
    let (world, signer) = with_a_bucket().await;
    let good = leased(
        &world,
        &signer,
        5,
        "provider-a",
        deployment(5, HASH_OF_BUCKET_1, replica_group(10), 7),
    )
    .await;
    // A deployment of another hash, of a group that does not require the capability, of a volume
    // of another class, and a lease of another provider with a window under 7 days.
    let other_hash = leased(
        &world,
        &signer,
        6,
        "provider-b",
        deployment(6, &"07".repeat(32), replica_group(10), 7),
    )
    .await;
    let no_capability = leased(
        &world,
        &signer,
        7,
        "provider-c",
        deployment(
            7,
            HASH_OF_BUCKET_1,
            group(
                ("capabilities/aura/mesh", "true"),
                [("class", "xs3"), ("persistent", "true")],
                10,
            ),
            7,
        ),
    )
    .await;
    let before = balance_of(&world, &hosting_account(1), "uact");

    // 11: not a replica deployment: the hash, the requirement.
    for (lease, why) in [(other_hash, "the hash"), (no_capability, "the requirement")] {
        let refused = declare(&world, &signer, declaration(lease))
            .await
            .unwrap_err();
        assert_eq!(
            (refused.0.as_str(), refused.1),
            ("xs3", 11),
            "{why}: {refused:?}"
        );
    }
    // 4: the chain takes only SYNC in stage 1a.
    let mut asynchronous = declaration(good.clone());
    asynchronous.mode = ReplicaMode::Async as i32;
    assert_eq!(
        declare(&world, &signer, asynchronous).await.unwrap_err().1,
        4
    );
    // 13: a lease that is none: the chain finds no such lease, or it does not last.
    let unleased = lease_of(99, "provider-a");
    assert_eq!(
        declare(&world, &signer, declaration(unleased))
            .await
            .unwrap_err()
            .1,
        13
    );
    assert_eq!(
        balance_of(&world, &hosting_account(1), "uact"),
        before,
        "a refused declaration takes no reserve"
    );
    assert!(replicas(&world, &signer).await.is_empty());

    // The good one goes through, and then it is a replica already: 9, lease taken.
    declare(&world, &signer, declaration(good.clone()))
        .await
        .unwrap();
    assert_eq!(
        declare(&world, &signer, declaration(good))
            .await
            .unwrap_err()
            .1,
        9
    );
}

#[scenario]
async fn one_provider_holds_one_replica_of_a_bucket() {
    let (world, signer) = with_a_bucket().await;
    let first = leased(
        &world,
        &signer,
        5,
        "provider-a",
        deployment(5, HASH_OF_BUCKET_1, replica_group(10), 7),
    )
    .await;
    let second = leased(
        &world,
        &signer,
        6,
        "provider-a",
        deployment(6, HASH_OF_BUCKET_1, replica_group(10), 7),
    )
    .await;
    declare(&world, &signer, declaration(first)).await.unwrap();

    let refused = declare(&world, &signer, declaration(second))
        .await
        .unwrap_err();

    assert_eq!((refused.0.as_str(), refused.1), ("xs3", 10), "{refused:?}");
}

#[scenario]
async fn a_lease_with_a_window_under_seven_days_is_no_replica() {
    let (world, signer) = with_a_bucket().await;
    world.market.script_bid(
        &x_ports_substitute::signer::substitute_public_key("provider-a").address(),
        ScriptedBid {
            price: 5,
            window: Some(std::time::Duration::from_secs(6 * 24 * 60 * 60)),
            fraction: 0,
            after_blocks: Some(1),
        },
    );
    let lease = leased(
        &world,
        &signer,
        5,
        "provider-a",
        deployment(5, HASH_OF_BUCKET_1, replica_group(10), 1),
    )
    .await;

    let refused = declare(&world, &signer, declaration(lease))
        .await
        .unwrap_err();

    assert_eq!((refused.0.as_str(), refused.1), ("xs3", 12), "{refused:?}");
}

#[scenario]
async fn the_primary_is_a_replica_learning_or_voting_of_the_bucket_and_nothing_else() {
    let (world, signer) = with_a_bucket().await;
    let lease = leased(
        &world,
        &signer,
        5,
        "provider-a",
        deployment(5, HASH_OF_BUCKET_1, replica_group(10), 7),
    )
    .await;
    let outcome = |outcome: Result<_, _>| match outcome {
        Ok(_) => Ok(()),
        Err(error) => Err(refusal(Err(error))),
    };
    let send = |message: MsgUpdateBucket| {
        let (world, signer) = (&world, &signer);
        async move {
            outcome(
                common::send(
                    world,
                    signer,
                    "alice",
                    vec![x_ports::chain::TxMessage::of(&message)],
                )
                .await,
            )
        }
    };

    // No replica is none of the bucket's: 7, replica not found.
    assert_eq!(send(update(lease.clone())).await.unwrap_err().1, 7);

    // A replica LEARNING is one the chain takes at once, before it votes.
    declare(&world, &signer, declaration(lease.clone()))
        .await
        .unwrap();
    send(update(lease.clone())).await.unwrap();
    assert_eq!(world.xs3.bucket(1).unwrap().primary, Some(lease.clone()));

    // The message replaces every setting of the bucket, so an update that names no primary
    // clears it: the empty lease is allowed.
    send(update(LeaseId::default())).await.unwrap();
    assert_eq!(
        world.xs3.bucket(1).unwrap().primary,
        Some(LeaseId::default())
    );
}

#[scenario]
async fn a_hosting_exec_of_the_update_is_refused_since_it_is_no_message_of_the_hosting_account() {
    let (world, signer) = with_a_bucket().await;
    let message = MsgHostingExec {
        signer: address("alice"),
        identity_id: 1,
        msgs: vec![any_of(&update(LeaseId::default()))],
    };

    let refused = refusal(
        common::send(
            &world,
            &signer,
            "alice",
            vec![x_ports::chain::TxMessage::of(&message)],
        )
        .await,
    );

    // ID-74: `MsgUpdateBucket` is not in the closed list of the hosting account's messages.
    assert_eq!(refused.0, "identity", "{refused:?}");
}

/// The account of the module `xs3`: the first 20 bytes of SHA-256 of its name, in bech32 with the
/// prefix `aura`, which the reserves are paid to (`SendCoinsFromAccountToModule`). Made outside
/// Rust, as the fee collector's address next to it in the node is.
const XS3_MODULE_ACCOUNT: &str = "aura14x272j6nkyuc0mnuuafyq5v6nydpv278l95u65";

fn xs3_provider(world: &ExampleWorld, label: &str) {
    let provider = x_ports_substitute::signer::substitute_public_key(label).address();
    world.market.add_provider(
        &provider,
        &[
            ("capabilities/aura/xs3", "true"),
            ("capabilities/storage/1/class", "xs3"),
            ("capabilities/storage/1/persistent", "true"),
        ],
    );
    world.market.script_bid(
        &provider,
        ScriptedBid {
            price: 5,
            fraction: 0,
            window: Some(std::time::Duration::from_secs(7 * 24 * 60 * 60)),
            after_blocks: Some(1),
        },
    );
}

fn scripted_replica(lease: LeaseId, state: ReplicaState, mode: ReplicaMode) -> Replica {
    Replica {
        bucket_id: 1,
        lease: Some(lease),
        state: state as i32,
        mode: mode as i32,
        replaces: Some(LeaseId::default()),
        voting_since: 0,
        retained_until: None,
        replaced_by: Some(LeaseId::default()),
        reserve: None,
    }
}

#[scenario]
async fn the_reserve_goes_to_the_module_account_of_xs3_and_a_fraction_of_a_price_rounds_up() {
    let (world, signer) = with_a_bucket().await;
    // The provider's price is 1 `uact` and one atom of it a block, which the grace of 432000
    // blocks makes 432000.000000000000432: the keeper rounds it up to a whole unit.
    world.market.script_bid(
        &x_ports_substitute::signer::substitute_public_key("provider-a").address(),
        ScriptedBid {
            price: 1,
            fraction: 1,
            window: Some(std::time::Duration::from_secs(7 * 24 * 60 * 60)),
            after_blocks: Some(1),
        },
    );
    let lease = leased(
        &world,
        &signer,
        5,
        "provider-a",
        deployment(5, HASH_OF_BUCKET_1, replica_group(10), 7),
    )
    .await;
    let hosting_before = balance_of(&world, &hosting_account(1), "uact");
    let module = x_core::Address::parse(XS3_MODULE_ACCOUNT).unwrap();
    assert_eq!(balance_of(&world, &module, "uact"), 0);

    declare(&world, &signer, declaration(lease)).await.unwrap();

    let reserve = GRACE + 1;
    assert_eq!(
        replicas(&world, &signer).await[0]
            .reserve
            .as_ref()
            .unwrap()
            .amount,
        reserve.to_string(),
        "the ceiling of 432000.000000000000432"
    );
    assert_eq!(
        hosting_before - balance_of(&world, &hosting_account(1), "uact"),
        reserve
    );
    assert_eq!(balance_of(&world, &module, "uact"), reserve);
}

#[scenario]
async fn only_the_hosting_account_of_the_buckets_organization_declares() {
    let (world, _) = with_a_bucket().await;
    let signer = Rc::new(SubstituteSigner::with_keys(&[
        "alice",
        "bob",
        "globex-active",
    ]));
    let globex = x_ports_substitute::signer::substitute_public_key("globex-active").address();
    world.node.set_account(
        &globex,
        NodeAccount::base(40, 0, vec![("uakt".to_owned(), 100_000_000)]),
    );
    // The hosting account of `globex`, identity 2, declares a replica of a bucket of `acme`.
    let declaration = MsgDeclareReplica {
        signer: hosting_account(2).to_string(),
        ..declaration(lease_of(5, "provider-a"))
    };

    let refused = refusal(
        hosted(
            &world,
            &signer,
            "globex-active",
            2,
            vec![any_of(&declaration)],
        )
        .await,
    );

    assert_eq!(
        (refused.0.as_str(), refused.1),
        ("xs3", x_ports::chain::xs3::NOT_ALLOWED.code),
        "{refused:?}"
    );
}

#[scenario]
async fn the_lease_of_a_replica_is_owned_by_the_hosting_account() {
    let (world, signer) = with_a_bucket().await;
    let leased_by_bob = LeaseId {
        owner: address("bob"),
        ..lease_of(5, "provider-a")
    };

    let refused = declare(&world, &signer, declaration(leased_by_bob))
        .await
        .unwrap_err();

    // Not the lease that is none (13): the owner is checked before the lease is looked up.
    assert_eq!(
        (refused.0.as_str(), refused.1),
        ("xs3", x_ports::chain::xs3::NOT_REPLICA_DEPLOYMENT.code),
        "{refused:?}"
    );
}

#[scenario]
async fn a_bucket_has_at_most_eight_active_replicas() {
    let (world, signer) = with_a_bucket().await;
    let mut leases = Vec::new();
    for number in 1..=9_u64 {
        let label = format!("backup-{number}");
        xs3_provider(&world, &label);
        leases.push(
            leased(
                &world,
                &signer,
                10 + number,
                &label,
                deployment(10 + number, HASH_OF_BUCKET_1, replica_group(10), 7),
            )
            .await,
        );
    }

    for lease in &leases[..8] {
        declare(&world, &signer, declaration(lease.clone()))
            .await
            .unwrap();
    }
    let refused = declare(&world, &signer, declaration(leases[8].clone()))
        .await
        .unwrap_err();

    assert_eq!(
        (refused.0.as_str(), refused.1),
        ("xs3", x_ports::chain::xs3::TOO_MANY_REPLICAS.code),
        "{refused:?}"
    );
    assert_eq!(replicas(&world, &signer).await.len(), 8);
}

#[scenario]
async fn a_replica_on_a_lease_that_closes_leaves_and_the_replica_of_the_lease_that_lasts_is_confirmed()
 {
    let (world, signer) = with_a_bucket().await;
    let provider_a = x_ports_substitute::signer::substitute_public_key("provider-a").address();
    for provider in ["provider-a", "provider-b"] {
        world.xs3.script_confirmation(
            &x_ports_substitute::signer::substitute_public_key(provider).address(),
            Some(8),
        );
    }
    world.market.script_bid(
        &provider_a,
        ScriptedBid {
            price: 5,
            fraction: 0,
            window: Some(std::time::Duration::from_secs(7 * 24 * 60 * 60)),
            after_blocks: Some(1),
        },
    );
    let closed = leased(
        &world,
        &signer,
        5,
        "provider-a",
        deployment(5, HASH_OF_BUCKET_1, replica_group(10), 7),
    )
    .await;
    let kept = leased(
        &world,
        &signer,
        6,
        "provider-b",
        deployment(6, HASH_OF_BUCKET_1, replica_group(10), 7),
    )
    .await;
    declare(&world, &signer, declaration(closed)).await.unwrap();
    declare(&world, &signer, declaration(kept)).await.unwrap();
    let close = aura_chain_sdk::aura::deployment::v1beta4::MsgCloseDeployment {
        id: Some(DeploymentId {
            owner: hosting_account(1).to_string(),
            dseq: 5,
        }),
    };
    hosted(&world, &signer, "alice", 1, vec![any_of(&close)])
        .await
        .unwrap();

    next_blocks(&world, 12);

    // The close of the deployment took its replica out of the bucket (`OnLeaseClosed`, which the
    // keeper runs in the message that closes the lease), so no server has anything to confirm
    // there; the server of the lease that lasts confirms its own.
    let held = replicas(&world, &signer).await;
    assert_eq!(
        held.len(),
        1,
        "the replica of the closed lease left the bucket"
    );
    assert_eq!(
        held[0].state,
        ReplicaState::Voting as i32,
        "the lease that lasts"
    );
}

#[scenario]
async fn a_primary_is_a_replica_in_the_mode_sync_and_learning_or_voting() {
    let (world, signer) = with_a_bucket().await;
    let send = |message: MsgUpdateBucket| {
        let (world, signer) = (&world, &signer);
        async move {
            match common::send(
                world,
                signer,
                "alice",
                vec![x_ports::chain::TxMessage::of(&message)],
            )
            .await
            {
                Ok(_) => Ok(()),
                Err(error) => Err(refusal(Err(error))),
            }
        }
    };
    let asynchronous = lease_of(5, "provider-a");
    let retained = lease_of(6, "provider-b");
    let voting = lease_of(7, "provider-c");
    world.xs3.script_replicas(
        1,
        vec![
            scripted_replica(
                asynchronous.clone(),
                ReplicaState::Voting,
                ReplicaMode::Async,
            ),
            scripted_replica(retained.clone(), ReplicaState::Retained, ReplicaMode::Sync),
            scripted_replica(voting.clone(), ReplicaState::Voting, ReplicaMode::Sync),
        ],
    );

    // 27: a replica in the mode ASYNC is no primary, whatever its state.
    let refused = send(update(asynchronous)).await.unwrap_err();
    assert_eq!(
        (refused.0.as_str(), refused.1),
        ("xs3", x_ports::chain::xs3::REPLICA_MODE.code),
        "{refused:?}"
    );
    // 8: a replica RETAINED is no primary, though it is in the mode SYNC.
    let refused = send(update(retained)).await.unwrap_err();
    assert_eq!(
        (refused.0.as_str(), refused.1),
        ("xs3", x_ports::chain::xs3::REPLICA_STATE.code),
        "{refused:?}"
    );
    // A replica VOTING in the mode SYNC is.
    send(update(voting.clone())).await.unwrap();
    assert_eq!(world.xs3.bucket(1).unwrap().primary, Some(voting));
}

/// Runs `act` once, at the end of the block that comes `after` seconds after the last: a
/// provider's transaction, or the escrow's own work, at a moment the scenario chooses.
fn at_next_block(
    world: &ExampleWorld,
    after: i64,
    act: impl Fn(&x_ports_substitute::chain_node::Bank<'_>) + 'static,
) {
    let done = std::cell::Cell::new(false);
    world.node.on_end_block(move |_height, bank| {
        if !done.replace(true) {
            act(bank);
        }
    });
    let at = world.node.block_time();
    world.node.commit_block_at(x_ports::clock::UnixTime {
        seconds: at.seconds + after,
        nanoseconds: at.nanoseconds,
    });
}

/// The lease of a replica closes with its payment, by its provider (`MsgCloseBid` after the
/// reclamation) or because its escrow ran out, and the hook of `xs3` (`xs3PaymentHook` of
/// `app/types/xs3.go`, `OnLeaseClosed`, `leave` of the keeper) takes the replica out: of a bucket
/// at term 0 it disappears and its reserve goes back to the hosting account, of one that had a
/// leader (term above 0) it is RETAINED until the end of the grace period with its reserve kept;
/// the primary is cleared when it was this replica.
#[scenario]
async fn a_lease_closed_by_its_provider_or_its_escrow_takes_its_replica_out_as_the_keeper_does() {
    for (how, term) in [
        ("provider", 0),
        ("provider", 2),
        ("escrow", 0),
        ("escrow", 2),
    ] {
        let (world, signer) = with_a_bucket().await;
        if term > 0 {
            world.xs3.script_settings(1, |bucket| bucket.term = term);
        }
        let lease = leased(
            &world,
            &signer,
            5,
            "provider-b",
            deployment(5, HASH_OF_BUCKET_1, replica_group(10), 7),
        )
        .await;
        let before = balance_of(&world, &hosting_account(1), "uact");
        declare(&world, &signer, declaration(lease.clone()))
            .await
            .unwrap();
        common::send(
            &world,
            &signer,
            "alice",
            vec![x_ports::chain::TxMessage::of(&update(lease.clone()))],
        )
        .await
        .unwrap();
        assert_eq!(world.xs3.bucket(1).unwrap().primary, Some(lease.clone()));
        let reserve = before - balance_of(&world, &hosting_account(1), "uact");
        assert_eq!(reserve, 8 * GRACE, "{how} {term}");

        let provider = x_ports_substitute::signer::substitute_public_key("provider-b").address();
        let owner = hosting_account(1).to_string();
        let market = world.market.clone();
        if how == "provider" {
            let (first_owner, first_provider, first_market) =
                (owner.clone(), provider.clone(), market.clone());
            at_next_block(&world, 1, move |bank| {
                first_market
                    .start_reclaim(bank, &first_provider, &first_owner, 5)
                    .unwrap();
            });
            at_next_block(&world, 7 * 24 * 60 * 60 + 10, move |bank| {
                market.withdraw_bid(bank, &provider, &owner, 5).unwrap();
            });
        } else {
            at_next_block(&world, 1, move |bank| {
                market.run_out_escrow(bank, &owner, 5).unwrap();
            });
        }

        let held = replicas(&world, &signer).await;
        let bucket = world.xs3.bucket(1).unwrap();
        let which = format!("{how}, term {term}: {held:?}");
        assert_eq!(bucket.primary, Some(LeaseId::default()), "{which}");
        if term == 0 {
            assert!(held.is_empty(), "{which}");
            assert_eq!(
                balance_of(&world, &hosting_account(1), "uact"),
                before,
                "the reserve is paid back: {which}"
            );
        } else {
            assert_eq!(held.len(), 1, "{which}");
            assert_eq!(held[0].state, ReplicaState::Retained as i32, "{which}");
            assert_eq!(
                held[0].retained_until.as_ref().map(|until| until.seconds),
                Some(world.node.block_time().seconds + 30 * 24 * 60 * 60),
                "{which}"
            );
            assert_eq!(held[0].replaced_by, Some(LeaseId::default()), "{which}");
            assert_eq!(
                balance_of(&world, &hosting_account(1), "uact"),
                before - reserve,
                "the reserve stays: {which}"
            );
        }
    }
}

/// A replica that is no replica LEARNING or VOTING is none the hook takes out (`onLeaseClosed`
/// skips it), and neither is a lease no replica holds.
#[scenario]
async fn the_hook_of_a_closed_lease_leaves_a_retained_replica_and_a_lease_without_one() {
    let (world, signer) = with_a_bucket().await;
    let lease = leased(
        &world,
        &signer,
        5,
        "provider-b",
        deployment(5, HASH_OF_BUCKET_1, replica_group(10), 7),
    )
    .await;
    let other = leased(
        &world,
        &signer,
        6,
        "provider-c",
        deployment(6, HASH_OF_BUCKET_1, replica_group(10), 7),
    )
    .await;
    declare(&world, &signer, declaration(lease.clone()))
        .await
        .unwrap();
    world.xs3.script_replicas(
        1,
        vec![Replica {
            state: ReplicaState::Retained as i32,
            ..replicas(&world, &signer).await[0].clone()
        }],
    );
    let owner = hosting_account(1).to_string();
    let market = world.market.clone();
    // The escrow of the deployment 6 runs out: no replica is at its lease. Then the one of the
    // deployment 5: its replica is RETAINED already.
    at_next_block(&world, 1, move |bank| {
        market.run_out_escrow(bank, &owner, 6).unwrap();
    });
    let owner = hosting_account(1).to_string();
    let market = world.market.clone();
    at_next_block(&world, 1, move |bank| {
        market.run_out_escrow(bank, &owner, 5).unwrap();
    });

    let held = replicas(&world, &signer).await;

    assert_eq!(held.len(), 1);
    assert_eq!(held[0].lease, Some(lease));
    assert_eq!(held[0].state, ReplicaState::Retained as i32);
    drop(other);
}

/// The keeper refuses a declaration at a lease whose provider started its reclamation
/// (`ErrLeaseReclaiming`): the lease still lasts, but it is on its way out.
#[scenario]
async fn a_declaration_at_a_lease_in_its_reclamation_is_refused() {
    let (world, signer) = with_a_bucket().await;
    let lease = leased(
        &world,
        &signer,
        5,
        "provider-b",
        deployment(5, HASH_OF_BUCKET_1, replica_group(10), 7),
    )
    .await;
    let provider = x_ports_substitute::signer::substitute_public_key("provider-b").address();
    let owner = hosting_account(1).to_string();
    let market = world.market.clone();
    at_next_block(&world, 1, move |bank| {
        market.start_reclaim(bank, &provider, &owner, 5).unwrap();
    });

    let refused = declare(&world, &signer, declaration(lease))
        .await
        .unwrap_err();

    assert_eq!((refused.0.as_str(), refused.1), ("xs3", 19), "{refused:?}");
    assert!(replicas(&world, &signer).await.is_empty());
}

// The end of a bucket and of its replicas (`MsgDeleteBucket`, the closing of a lease, the grace
// period; aura-node-modules `xs3/keeper`: `DeleteBucket`, `leave`, `OnLeaseClosed`, the
// `EndBlocker`'s retention and `destroyBucket`).

const GRACE_SECONDS: i64 = 30 * 24 * 60 * 60;

fn provider_address(label: &str) -> x_core::Address {
    x_ports_substitute::signer::substitute_public_key(label).address()
}

/// A bucket 1 with the replicas of provider-b (dseq 5) and provider-c (dseq 6), both leased and
/// declared; `term` is the term the chain holds (0 until a leader is elected, which the substitute
/// does not do, so a scenario scripts it).
async fn with_two_replicas(term: u64) -> (ExampleWorld, Rc<SubstituteSigner>) {
    let (world, signer) = with_a_bucket().await;
    for (dseq, label) in [(5, "provider-b"), (6, "provider-c")] {
        world
            .xs3
            .script_confirmation(&provider_address(label), Some(1));
        let lease = leased(
            &world,
            &signer,
            dseq,
            label,
            deployment(dseq, HASH_OF_BUCKET_1, replica_group(10), 7),
        )
        .await;
        declare(&world, &signer, declaration(lease)).await.unwrap();
    }
    next_blocks(&world, 3);
    world.xs3.script_settings(1, |bucket| bucket.term = term);

    (world, signer)
}

async fn close_deployments(world: &ExampleWorld, signer: &Rc<SubstituteSigner>, dseqs: &[u64]) {
    let closes = dseqs
        .iter()
        .map(|dseq| {
            any_of(
                &aura_chain_sdk::aura::deployment::v1beta4::MsgCloseDeployment {
                    id: Some(DeploymentId {
                        owner: hosting_account(1).to_string(),
                        dseq: *dseq,
                    }),
                },
            )
        })
        .collect();
    hosted(world, signer, "alice", 1, closes).await.unwrap();
}

async fn delete_bucket(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
) -> Result<(), (String, u32, String)> {
    let message = x_ports::chain::TxMessage::of(&aura_chain_sdk::aura::xs3::v1::MsgDeleteBucket {
        signer: address("alice"),
        bucket_id: 1,
    });
    match common::send(world, signer, "alice", vec![message]).await {
        Ok(_) => Ok(()),
        Err(error) => Err(refusal(Err(error))),
    }
}

fn jump_to(world: &ExampleWorld, seconds: i64) {
    world.node.commit_block_at(x_ports::clock::UnixTime {
        seconds,
        nanoseconds: 0,
    });
}

/// What the lease of the deployment `dseq` drew from its escrow until it closed: its price a block
/// for the blocks the substitute ran between the lease and its close.
fn drawn_by_the_lease_of(world: &ExampleWorld, dseq: u64) -> u128 {
    let leases = world.market.leases();
    let lease = leases
        .iter()
        .find(|lease| lease.id.as_ref().is_some_and(|id| id.dseq == dseq))
        .unwrap();
    let price: u128 = lease.price.as_ref().unwrap().amount.parse().unwrap();

    price / 1_000_000_000_000_000_000 * u128::try_from(lease.closed_on - lease.created_at).unwrap()
}

#[scenario]
async fn a_closed_deployment_removes_the_replica_of_a_bucket_without_a_leader_and_pays_everything_back()
 {
    let (world, signer) = with_two_replicas(0).await;
    let hosting = hosting_account(1);
    let uact = balance_of(&world, &hosting, "uact");
    let module = x_core::Address::parse(XS3_MODULE_ACCOUNT).unwrap();
    assert_eq!(balance_of(&world, &module, "uact"), (8 + 7) * GRACE);

    close_deployments(&world, &signer, &[5]).await;

    // The replica is gone with its reserve paid back to the hosting account (`leave` at term 0),
    // beside the deposit of the deployment, which the close of the deployment returns.
    let held = replicas(&world, &signer).await;
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].lease, Some(lease_of(6, "provider-c")));
    // The lease drew its 8 uact a block from the deposit until the close, and the provider got it.
    let drawn = drawn_by_the_lease_of(&world, 5);
    assert!(drawn > 0);
    assert_eq!(
        balance_of(&world, &hosting, "uact") - uact,
        8 * GRACE + 5_000_000 - drawn
    );
    assert_eq!(balance_of(&world, &module, "uact"), 7 * GRACE);
    assert!(!world.market.deployments()[0].open);
    // The bucket stays; only the end of its replicas does not destroy it.
    assert!(!world.xs3.bucket(1).unwrap().destroyed);
}

#[scenario]
async fn a_closed_deployment_retains_the_replica_of_a_bucket_with_a_leader_and_the_grace_pays_its_provider()
 {
    let (world, signer) = with_two_replicas(1).await;
    let hosting = hosting_account(1);
    let uact = balance_of(&world, &hosting, "uact");
    let module = x_core::Address::parse(XS3_MODULE_ACCOUNT).unwrap();
    let provider = provider_address("provider-b");
    let paid = balance_of(&world, &provider, "uact");

    close_deployments(&world, &signer, &[5]).await;
    let left = world.node.block_time().seconds;

    // RETAINED until the block time plus the grace period; the reserve stays with the module.
    let held = replicas(&world, &signer).await;
    assert_eq!(held[0].state, ReplicaState::Retained as i32);
    assert_eq!(
        held[0].retained_until.as_ref().unwrap().seconds,
        left + GRACE_SECONDS
    );
    // The lease drew its 8 uact a block from the deposit until the close, and the provider got it.
    let drawn = drawn_by_the_lease_of(&world, 5);
    assert!(drawn > 0);
    assert_eq!(
        balance_of(&world, &hosting, "uact") - uact,
        5_000_000 - drawn
    );
    assert_eq!(balance_of(&world, &provider, "uact") - paid, drawn);
    assert_eq!(balance_of(&world, &module, "uact"), (8 + 7) * GRACE);

    jump_to(&world, left + GRACE_SECONDS - 1);
    assert_eq!(replicas(&world, &signer).await.len(), 2);
    jump_to(&world, left + GRACE_SECONDS);

    // The reserve goes to the provider of the lease and does not come back; the other replica
    // is still there, so the bucket is too.
    let held = replicas(&world, &signer).await;
    assert_eq!(held.len(), 1);
    assert_eq!(
        balance_of(&world, &provider, "uact") - paid,
        8 * GRACE + drawn
    );
    assert_eq!(
        balance_of(&world, &hosting, "uact") - uact,
        5_000_000 - drawn
    );
    assert!(!world.xs3.bucket(1).unwrap().destroyed);
}

#[scenario]
async fn the_last_replica_that_leaves_a_bucket_with_a_leader_destroys_it_after_the_grace() {
    let (world, signer) = with_two_replicas(1).await;
    let uakt = balance_of(&world, &hosting_account(1), "uakt");

    close_deployments(&world, &signer, &[5, 6]).await;
    let left = world.node.block_time().seconds;
    assert!(!world.xs3.bucket(1).unwrap().destroyed);
    jump_to(&world, left + GRACE_SECONDS);

    // `destroyReady`: the deposit goes back to the hosting account and the name is free.
    let bucket = world.xs3.bucket(1).unwrap();
    assert!(bucket.destroyed);
    assert!(!bucket.deleted);
    assert_eq!(
        balance_of(&world, &hosting_account(1), "uakt") - uakt,
        DEPOSIT
    );
    assert!(replicas(&world, &signer).await.is_empty());
}

const DEPOSIT: u128 = 1_000_000;

#[scenario]
async fn deleting_a_bucket_without_a_leader_removes_its_replicas_pays_back_and_destroys_it() {
    let (world, signer) = with_two_replicas(0).await;
    let hosting = hosting_account(1);
    let (uact, uakt) = (
        balance_of(&world, &hosting, "uact"),
        balance_of(&world, &hosting, "uakt"),
    );

    delete_bucket(&world, &signer).await.unwrap();

    let bucket = world.xs3.bucket(1).unwrap();
    assert!(bucket.destroyed && bucket.deleted);
    assert!(replicas(&world, &signer).await.is_empty());
    assert_eq!(balance_of(&world, &hosting, "uact") - uact, (8 + 7) * GRACE);
    assert_eq!(balance_of(&world, &hosting, "uakt") - uakt, DEPOSIT);
    // The deletion closes no lease: the deployments stay open until the owner closes them.
    assert!(world.market.deployments().iter().all(|held| held.open));
}

#[scenario]
async fn deleting_a_bucket_with_a_leader_retains_its_replicas_and_the_grace_ends_it() {
    let (world, signer) = with_two_replicas(1).await;
    let hosting = hosting_account(1);
    let (uact, uakt) = (
        balance_of(&world, &hosting, "uact"),
        balance_of(&world, &hosting, "uakt"),
    );

    delete_bucket(&world, &signer).await.unwrap();
    let left = world.node.block_time().seconds;

    let bucket = world.xs3.bucket(1).unwrap();
    assert!(bucket.deleted && !bucket.destroyed);
    for replica in replicas(&world, &signer).await {
        assert_eq!(replica.state, ReplicaState::Retained as i32);
        assert_eq!(
            replica.retained_until.unwrap().seconds,
            left + GRACE_SECONDS
        );
    }
    // Nothing is paid back yet and the name is still taken.
    assert_eq!(balance_of(&world, &hosting, "uact"), uact);
    assert_eq!(balance_of(&world, &hosting, "uakt"), uakt);
    let again = delete_bucket(&world, &signer).await.unwrap_err();
    assert_eq!(
        (again.0.as_str(), again.1),
        ("xs3", x_ports::chain::xs3::BUCKET_DELETED.code),
        "{again:?}"
    );

    jump_to(&world, left + GRACE_SECONDS);

    assert!(world.xs3.bucket(1).unwrap().destroyed);
    assert!(replicas(&world, &signer).await.is_empty());
    assert_eq!(balance_of(&world, &hosting, "uakt") - uakt, DEPOSIT);
    assert_eq!(balance_of(&world, &hosting, "uact"), uact);
    assert_eq!(
        balance_of(&world, &provider_address("provider-b"), "uact"),
        8 * GRACE
    );
    assert_eq!(
        balance_of(&world, &provider_address("provider-c"), "uact"),
        7 * GRACE
    );
}

#[scenario]
async fn closing_the_deployments_after_the_deletion_does_not_move_the_end_of_the_grace() {
    let (world, signer) = with_two_replicas(1).await;
    delete_bucket(&world, &signer).await.unwrap();
    let left = world.node.block_time().seconds;
    next_blocks(&world, 5);

    close_deployments(&world, &signer, &[5, 6]).await;

    for replica in replicas(&world, &signer).await {
        assert_eq!(
            replica.retained_until.unwrap().seconds,
            left + GRACE_SECONDS
        );
    }
}

#[scenario]
async fn closing_the_deployments_before_the_deletion_starts_the_grace_at_the_close() {
    let (world, signer) = with_two_replicas(1).await;
    close_deployments(&world, &signer, &[5, 6]).await;
    let closed = world.node.block_time().seconds;
    next_blocks(&world, 5);

    delete_bucket(&world, &signer).await.unwrap();

    let bucket = world.xs3.bucket(1).unwrap();
    assert!(bucket.deleted && !bucket.destroyed);
    for replica in replicas(&world, &signer).await {
        assert_eq!(
            replica.retained_until.unwrap().seconds,
            closed + GRACE_SECONDS
        );
    }
}

#[scenario]
async fn the_lease_of_the_primary_that_closes_clears_the_primary_and_the_last_leader_makes_the_bucket_read_only()
 {
    let (world, signer) = with_two_replicas(1).await;
    let send = |message: MsgUpdateBucket| {
        let (world, signer) = (&world, &signer);
        async move {
            common::send(
                world,
                signer,
                "alice",
                vec![x_ports::chain::TxMessage::of(&message)],
            )
            .await
            .unwrap()
        }
    };
    send(update(lease_of(5, "provider-b"))).await;
    assert_eq!(
        world.xs3.bucket(1).unwrap().primary,
        Some(lease_of(5, "provider-b"))
    );

    close_deployments(&world, &signer, &[5]).await;
    let bucket = world.xs3.bucket(1).unwrap();
    assert_eq!(bucket.primary, Some(LeaseId::default()));
    assert!(bucket.read_only_since.is_none(), "provider-c still leads");

    close_deployments(&world, &signer, &[6]).await;
    assert!(world.xs3.bucket(1).unwrap().read_only_since.is_some());
}

#[scenario]
async fn deleting_a_bucket_with_a_leader_whose_last_leading_replica_leaves_makes_it_read_only() {
    let (world, signer) = with_two_replicas(1).await;
    assert!(world.xs3.bucket(1).unwrap().read_only_since.is_none());

    delete_bucket(&world, &signer).await.unwrap();

    // `settleReadOnly` of the delete: it is deleted, and reads only from this block.
    let bucket = world.xs3.bucket(1).unwrap();
    assert!(bucket.deleted && !bucket.destroyed);
    assert!(bucket.read_only_since.is_some());
}

#[scenario]
async fn deleting_a_bucket_that_had_a_leader_and_has_no_replica_left_destroys_it_at_once() {
    let (world, signer) = with_two_replicas(3).await;
    world.xs3.script_replicas(1, vec![]);
    let hosting = hosting_account(1);
    let uakt = balance_of(&world, &hosting, "uakt");

    delete_bucket(&world, &signer).await.unwrap();

    // `bucketHasData` is false without a replica: the delete destroys the bucket itself.
    let bucket = world.xs3.bucket(1).unwrap();
    assert!(bucket.destroyed && bucket.deleted);
    assert_eq!(balance_of(&world, &hosting, "uakt") - uakt, DEPOSIT);
}

#[scenario]
async fn the_close_of_a_lease_by_its_provider_retains_the_replica_of_a_bucket_with_a_leader() {
    let (world, signer) = with_two_replicas(1).await;
    let (market, owner) = (world.market.clone(), hosting_account(1).to_string());
    let provider = provider_address("provider-b");
    let phase = std::rc::Rc::new(std::cell::Cell::new(0_u8));
    let seen = phase.clone();
    world
        .node
        .on_end_block(move |_height, bank| match seen.get() {
            0 => {
                market.start_reclaim(bank, &provider, &owner, 5).unwrap();
                seen.set(1);
            }
            1 => {
                market.withdraw_bid(bank, &provider, &owner, 5).unwrap();
                seen.set(2);
            }
            _ => {}
        });
    next_blocks(&world, 1);
    // The window of the reclamation is 7 days.
    let started = world.node.block_time().seconds;
    jump_to(&world, started + 7 * 24 * 60 * 60 + 1);
    let left = world.node.block_time().seconds;

    // `OnLeaseClosed` ran for the provider's close: the replica is retained from this block.
    assert_eq!(phase.get(), 2);
    let held = replicas(&world, &signer).await;
    assert_eq!(held[0].state, ReplicaState::Retained as i32);
    assert_eq!(
        held[0].retained_until.as_ref().unwrap().seconds,
        left + GRACE_SECONDS
    );
    assert_eq!(held[1].state, ReplicaState::Voting as i32);
}

#[scenario]
async fn the_escrow_that_runs_out_retains_the_replica_of_a_bucket_with_a_leader() {
    let (world, signer) = with_two_replicas(1).await;
    let (market, owner) = (world.market.clone(), hosting_account(1).to_string());
    let done = std::rc::Rc::new(std::cell::Cell::new(false));
    let seen = done.clone();
    world.node.on_end_block(move |_height, bank| {
        if !seen.get() {
            market.run_out_escrow(bank, &owner, 5).unwrap();
            seen.set(true);
        }
    });
    next_blocks(&world, 1);
    let left = world.node.block_time().seconds;

    // `OnLeaseClosed` ran for the lease the escrow closed.
    assert!(done.get());
    let held = replicas(&world, &signer).await;
    assert_eq!(held[0].state, ReplicaState::Retained as i32);
    assert_eq!(
        held[0].retained_until.as_ref().unwrap().seconds,
        left + GRACE_SECONDS
    );
    assert_eq!(held[1].state, ReplicaState::Voting as i32);
}

fn suspension(lease: LeaseId) -> MsgSuspendReplica {
    MsgSuspendReplica {
        signer: address("alice"),
        bucket_id: 1,
        lease: Some(lease),
    }
}

async fn suspend_replica(
    world: &ExampleWorld,
    signer: &Rc<SubstituteSigner>,
    key: &str,
    message: MsgSuspendReplica,
) -> Result<(), (String, u32, String)> {
    let message = MsgSuspendReplica {
        signer: address(key),
        ..message
    };

    match common::send(
        world,
        signer,
        key,
        vec![x_ports::chain::TxMessage::of(&message)],
    )
    .await
    {
        Ok(_) => Ok(()),
        Err(error) => Err(refusal(Err(error))),
    }
}

/// `MsgSuspendReplica` (XS-23, `SuspendReplica` of the keeper): the manager sets a replica VOTING
/// back to LEARNING, which keeps `voting_since`; the replica must be one of the bucket and VOTING,
/// and the signer the manager. The keeper's order is the bucket, the replica, its state, the signer.
#[scenario]
async fn a_suspension_sets_a_voting_replica_back_to_learning_and_keeps_when_it_began_to_vote() {
    let (world, signer) = with_two_replicas(0).await;
    let before = replicas(&world, &signer).await;
    assert_eq!(before[0].state, ReplicaState::Voting as i32);
    assert!(before[0].voting_since > 0);

    suspend_replica(
        &world,
        &signer,
        "alice",
        suspension(lease_of(5, "provider-b")),
    )
    .await
    .unwrap();

    let after = replicas(&world, &signer).await;
    assert_eq!(after[0].state, ReplicaState::Learning as i32);
    assert_eq!(after[0].voting_since, before[0].voting_since, "kept");
    assert_eq!(after[0].mode, before[0].mode);
    assert_eq!(after[0].reserve, before[0].reserve, "no money moves");
    assert_eq!(after[1], before[1], "the other replica is untouched");
    // Term 0: no leader yet, so the bucket is not read-only whatever leads.
    assert!(world.xs3.bucket(1).unwrap().read_only_since.is_none());

    // A replica that is LEARNING is no replica to suspend (`ErrReplicaState`, 8).
    let refused = suspend_replica(
        &world,
        &signer,
        "alice",
        suspension(lease_of(5, "provider-b")),
    )
    .await
    .unwrap_err();
    assert_eq!(
        (refused.0.as_str(), refused.1),
        ("xs3", x_ports::chain::xs3::REPLICA_STATE.code),
        "{refused:?}"
    );
}

#[scenario]
async fn a_suspension_is_refused_for_a_replica_that_is_none_of_the_bucket_or_not_voting_or_a_signer_that_is_no_manager()
 {
    let (world, signer) = with_two_replicas(0).await;
    let code = |refused: (String, u32, String)| (refused.0, refused.1);
    let expect = |error: x_ports::chain::RegisteredError| ("xs3".to_owned(), error.code);

    // No replica at the lease (`ErrReplicaNotFound`, 7), and no bucket (`ErrBucketNotFound`, 2).
    let refused = suspend_replica(
        &world,
        &signer,
        "alice",
        suspension(lease_of(9, "provider-b")),
    )
    .await
    .unwrap_err();
    assert_eq!(
        code(refused),
        expect(x_ports::chain::xs3::REPLICA_NOT_FOUND)
    );
    let refused = suspend_replica(
        &world,
        &signer,
        "alice",
        MsgSuspendReplica {
            bucket_id: 99,
            ..suspension(lease_of(5, "provider-b"))
        },
    )
    .await
    .unwrap_err();
    assert_eq!(code(refused), expect(x_ports::chain::xs3::BUCKET_NOT_FOUND));

    // A replica RETAINED is no voting replica, and the state is checked before the signer.
    let replica = |dseq: u64, label: &str, state: ReplicaState| Replica {
        bucket_id: 1,
        lease: Some(lease_of(dseq, label)),
        state: state as i32,
        mode: ReplicaMode::Sync as i32,
        ..Replica::default()
    };
    world.xs3.script_replicas(
        1,
        vec![
            replica(5, "provider-b", ReplicaState::Retained),
            replica(6, "provider-c", ReplicaState::Voting),
        ],
    );
    let bob = x_ports_substitute::signer::substitute_public_key("bob").address();
    world.aura.add_owned_identity("acme/ci", "acme", &bob);
    for key in ["alice", "bob"] {
        let refused = suspend_replica(&world, &signer, key, suspension(lease_of(5, "provider-b")))
            .await
            .unwrap_err();
        assert_eq!(
            code(refused),
            expect(x_ports::chain::xs3::REPLICA_STATE),
            "{key}"
        );
    }

    // The active key of another identity of the organization is no manager (`ErrNotAllowed`, 18),
    // and nothing changed.
    let refused = suspend_replica(
        &world,
        &signer,
        "bob",
        suspension(lease_of(6, "provider-c")),
    )
    .await
    .unwrap_err();
    assert_eq!(code(refused), expect(x_ports::chain::xs3::NOT_ALLOWED));
    let held = replicas(&world, &signer).await;
    assert_eq!(held[1].state, ReplicaState::Voting as i32);

    // `ValidateBasic`: a lease that is no lease is `ErrInvalidBucket` ("lease: ...").
    let refused = suspend_replica(&world, &signer, "alice", suspension(LeaseId::default()))
        .await
        .unwrap_err();
    assert_eq!(
        (refused.0.as_str(), refused.1),
        ("xs3", x_ports::chain::xs3::INVALID_BUCKET.code),
        "{refused:?}"
    );
    assert!(refused.2.contains("lease"), "{refused:?}");
}

#[scenario]
async fn a_suspension_keeps_the_leader_and_makes_the_bucket_read_only_when_no_leading_replica_stays()
 {
    // The bucket has a term and the replica of provider-b is its leader.
    let (world, signer) = with_two_replicas(1).await;
    world
        .xs3
        .script_settings(1, |bucket| bucket.leader = Some(lease_of(5, "provider-b")));

    // The other replica leads too: the bucket stays as it is. The keeper never writes the leader
    // in a suspension (XS-11: only the EndBlocker does), and the substitute elects none, so the
    // leader stays the replica that was suspended.
    suspend_replica(
        &world,
        &signer,
        "alice",
        suspension(lease_of(5, "provider-b")),
    )
    .await
    .unwrap();
    let bucket = world.xs3.bucket(1).unwrap();
    assert_eq!(
        bucket.leader,
        Some(lease_of(5, "provider-b")),
        "a suspension leaves the leader as it is"
    );
    assert!(bucket.read_only_since.is_none(), "provider-c still leads");
    assert_eq!(bucket.term, 1);

    // The last leading replica: the manager may suspend it (XS-23), and the bucket reads only
    // from the block of the suspension (`settleReadOnly`).
    world
        .xs3
        .script_settings(1, |bucket| bucket.leader = Some(lease_of(6, "provider-c")));
    let at = world.node.block_time().seconds;
    suspend_replica(
        &world,
        &signer,
        "alice",
        suspension(lease_of(6, "provider-c")),
    )
    .await
    .unwrap();
    let bucket = world.xs3.bucket(1).unwrap();
    assert!(bucket.read_only_since.is_some(), "{bucket:?}");
    assert!(bucket.read_only_since.unwrap().seconds >= at);
    assert_eq!(
        bucket.leader,
        Some(lease_of(6, "provider-c")),
        "with no leading replica left the leader stays"
    );
    let held = replicas(&world, &signer).await;
    assert!(
        held.iter()
            .all(|replica| replica.state == ReplicaState::Learning as i32),
        "{held:?}"
    );

    // A replica in the mode ASYNC leads only in a bucket of `min_copies` 1: with 2 it is not
    // leading, so its suspension does not end the leading of the bucket.
    let (world, signer) = with_two_replicas(1).await;
    world.xs3.script_settings(1, |bucket| bucket.min_copies = 2);
    let mut scripted = replicas(&world, &signer).await;
    scripted[1].mode = ReplicaMode::Async as i32;
    world.xs3.script_replicas(1, scripted);
    suspend_replica(
        &world,
        &signer,
        "alice",
        suspension(lease_of(6, "provider-c")),
    )
    .await
    .unwrap();
    assert!(world.xs3.bucket(1).unwrap().read_only_since.is_none());
    // The one that leads was the last: the bucket is read-only.
    suspend_replica(
        &world,
        &signer,
        "alice",
        suspension(lease_of(5, "provider-b")),
    )
    .await
    .unwrap();
    assert!(world.xs3.bucket(1).unwrap().read_only_since.is_some());
}
