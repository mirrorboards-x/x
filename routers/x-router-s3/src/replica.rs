//! What `mb` makes for each replica of a new bucket before it is declared (XS-8, XS-12, XS-13):
//! the deployment of the fixed group, the hash that names it a replica's, the lease that takes a
//! provider's bid, and the choice of that bid. The declaration of the replica (`MsgDeclareReplica`,
//! with its reserve) is the next step.

use std::time::Duration;

use aura_chain_sdk::aura::base::attributes::v1::{Attribute, PlacementRequirements};
use aura_chain_sdk::aura::base::deposit::v1::{Deposit, Source};
use aura_chain_sdk::aura::base::resources::v1beta4::{
    Cpu, Gpu, Memory, ResourceValue, Resources, Storage,
};
use aura_chain_sdk::aura::deployment::v1::DeploymentId;
use aura_chain_sdk::aura::deployment::v1beta4::{GroupSpec, MsgCreateDeployment, ResourceUnit};
use aura_chain_sdk::aura::market::v1beta5::Bid;
use aura_chain_sdk::cosmos::base::v1beta1::{Coin as ChainCoin, DecCoin};
use serde::Serialize;
use sha2::{Digest, Sha256};
use utoipa::ToSchema;
use x_core::{Coin, DecimalString, Failure};
use x_ports::chain::deployment::reclamation_of;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::market::bid_window;
use x_ports::chain::provider::{XS3_CAPABILITY, XS3_VOLUME};

use crate::price::MaxPrice;
use crate::swap::ACT;

/// The least reclamation window a lease of a replica has (XS-9, XS-12): 7 days. The deployment
/// asks for it, so the market refuses a bid that offers less, and `MsgDeclareReplica` would
/// refuse the lease of one it let through.
pub const MIN_RECLAMATION_WINDOW: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The most replicas a bucket has: XS-9's `MaxActiveReplicas`. It also keeps the batch of
/// deployments under the 16 messages of a `MsgHostingExec` (ID-74).
pub const MAX_REPLICAS: usize = 8;

/// The CPU of a replica's unit in millicores, the chain's minimum: a replica does not use it
/// (XS-12).
pub const CPU_MILLICORES: u32 = 10;
/// The memory of a replica's unit in bytes, the chain's minimum (1 MiB).
pub const MEMORY_BYTES: u64 = 1 << 20;

const DOMAIN: &[u8] = b"aura/xs3/replica/v1";

/// A transaction of the replicas, whose gas the plan assumes because it comes after the swap and
/// the create, and which the command simulates before it signs (`replicas_gas_over_expected`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// One `MsgHostingExec` for the deployments of all the replicas: its gas follows their
    /// number, not the bids.
    CreateDeployments,
    /// One `MsgHostingExec` for the lease of one replica: it closes every losing open bid of the
    /// order and refunds its deposit.
    CreateLease,
    /// One `MsgHostingExec` for the close of the deployment of one replica that got no bid: it
    /// closes every open bid of the order and refunds its deposit.
    CloseDeployment,
}

/// The gas the chain measured for the steps, on the whole application (aura-node 316250d9,
/// `app/xs3_replica_steps_gas_test.go`, after 78a30611, where an order takes exactly
/// `OrderMaxBids` bids), and what `x` assumes: each constant is the measured row times 1.5,
/// rounded up. They are the one place to change.
///
/// - the deployments, one batch of n replicas, a volume of 32 TiB: 173 532 at n = 1, 281 952 at
///   n = 2, 932 490 at n = 8, so `100_000 + 163_000 n`;
/// - one lease: 213 422 with 0 losing bids, 285 457 with 1, 1 570 567 with 19, so
///   `330_000 + 108_100` for each of the `OrderMaxBids - 1` losing bids;
/// - one close of a deployment: 160 698 with 0 open bids, 234 093 with 1, 1 617 006 with 20, so
///   `250_000 + 110_100` for each of the `OrderMaxBids` open bids.
mod measured {
    pub const DEPLOYMENTS_BASE: u64 = 100_000;
    pub const PER_DEPLOYMENT: u64 = 163_000;
    pub const LEASE_BASE: u64 = 330_000;
    pub const PER_LOSING_BID: u64 = 108_100;
    pub const CLOSE_BASE: u64 = 250_000;
    pub const PER_OPEN_BID: u64 = 110_100;
}

impl Step {
    /// What the step does, for a message.
    pub fn text(self) -> &'static str {
        match self {
            Self::CreateDeployments => "creating the deployments",
            Self::CreateLease => "creating a lease",
            Self::CloseDeployment => "closing the deployment of a replica without a bid",
        }
    }

    /// The gas the plan assumes for the step's `MsgHostingExec`, for `replicas` replicas and the
    /// market's `OrderMaxBids`. An order takes at most `order_max_bids` bids (aura-node 78a30611
    /// refuses a bid when the order has that many already): a lease has the winner and at most
    /// `order_max_bids - 1` losing bids to close, a close up to `order_max_bids` open ones.
    pub fn expected_gas(self, replicas: u64, order_max_bids: u64) -> u64 {
        use measured::*;

        match self {
            Self::CreateDeployments => DEPLOYMENTS_BASE + PER_DEPLOYMENT * replicas,
            Self::CreateLease => LEASE_BASE + PER_LOSING_BID * order_max_bids.saturating_sub(1),
            Self::CloseDeployment => CLOSE_BASE + PER_OPEN_BID * order_max_bids,
        }
    }
}

/// The hash of the deployment of a replica of bucket `bucket_id` (XS-8): SHA-256 of
/// `aura/xs3/replica/v1` and the identifier as 8 bytes, big-endian.
pub fn deployment_hash(bucket_id: u64) -> Vec<u8> {
    Sha256::new()
        .chain_update(DOMAIN)
        .chain_update(bucket_id.to_be_bytes())
        .finalize()
        .to_vec()
}

/// The `dseq` of the deployment of the replica at `place` (0 for the primary, then the backups):
/// the latest block `height` at execution in the high 56 bits and the place, under 256, in the
/// low 8. No two replicas of a batch share one, and the `dseq` of a later attempt, a block or
/// more later, is another, though a closed deployment keeps its `dseq` on the chain. It does not
/// depend on the bucket: `x` finds the deployments of a bucket again by their hash and owner,
/// never by this number.
///
/// Two `mb` of one organization that read the same latest block make the same `dseq`, and the
/// chain refuses the second batch of deployments as a whole (`ErrDeploymentExists`), so nothing
/// of it is taken. A collision found when the batch is simulated is retried once, after a wait
/// for a block above the one read; a collision in the block (the other batch came between the
/// simulation and the block) ends that `mb` as `replica_steps_interrupted`.
pub fn dseq(height: u64, place: usize) -> Result<u64, Failure> {
    let place = u8::try_from(place).ok().map(u64::from);

    match (height.checked_mul(1 << 8), place) {
        (Some(high), Some(place)) => Ok(high | place),
        _ => Err(NODE_ANSWER_UNREADABLE.failure(format!(
            "height {height} and place {place:?} make no deployment sequence"
        ))),
    }
}

fn value(number: u64) -> Option<ResourceValue> {
    Some(ResourceValue {
        val: number.to_string().into_bytes().into(),
    })
}

fn attribute((key, value): (&str, &str)) -> Attribute {
    Attribute {
        key: key.to_owned(),
        value: value.to_owned(),
    }
}

/// The group of a replica (XS-12): it requires the capability of XS3 and nothing else, and has one
/// unit of count 1 at the chain's minimum of CPU and memory, with one persistent volume of class
/// `xs3` of the quota's size, at the price. The GPU is there with no units, which the chain's
/// validation wants.
fn group(quota_bytes: u64, price: MaxPrice) -> GroupSpec {
    GroupSpec {
        name: "xs3".to_owned(),
        requirements: Some(PlacementRequirements {
            signed_by: None,
            attributes: vec![attribute(XS3_CAPABILITY)],
        }),
        resources: vec![ResourceUnit {
            resource: Some(Resources {
                id: 1,
                cpu: Some(Cpu {
                    units: value(u64::from(CPU_MILLICORES)),
                    attributes: vec![],
                }),
                memory: Some(Memory {
                    quantity: value(MEMORY_BYTES),
                    attributes: vec![],
                }),
                storage: vec![Storage {
                    name: "data".to_owned(),
                    quantity: value(quota_bytes),
                    attributes: XS3_VOLUME.into_iter().map(attribute).collect(),
                }],
                gpu: Some(Gpu {
                    units: value(0),
                    attributes: vec![],
                }),
                endpoints: vec![],
            }),
            count: 1,
            price: Some(DecCoin {
                denom: ACT.to_owned(),
                amount: price.atoms().to_string(),
            }),
        }],
    }
}

/// The `MsgCreateDeployment` of a replica of bucket `bucket_id`, owned by the hosting account,
/// with the deposit paid from its balance and the reclamation window XS-12 asks for.
pub fn creation(
    owner: &str,
    dseq: u64,
    bucket_id: u64,
    quota_bytes: u64,
    price: MaxPrice,
    deposit: &ChainCoin,
) -> MsgCreateDeployment {
    MsgCreateDeployment {
        id: Some(DeploymentId {
            owner: owner.to_owned(),
            dseq,
        }),
        groups: vec![group(quota_bytes, price)],
        hash: deployment_hash(bucket_id).into(),
        deposit: Some(Deposit {
            amount: Some(deposit.clone()),
            sources: vec![Source::Balance as i32],
        }),
        reclamation: Some(reclamation_of(MIN_RECLAMATION_WINDOW)),
    }
}

/// The volume of a replica's group.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = S3ReplicaVolume)]
pub struct Volume {
    pub class: String,
    pub persistent: bool,
    pub bytes: DecimalString,
}

impl Volume {
    /// The volume of a replica, whose class and persistence `XS3_VOLUME` defines once (XS-12).
    fn of_xs3(quota_bytes: u64) -> Self {
        let defined = |key: &str| {
            XS3_VOLUME
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| *value)
                .unwrap_or_else(|| panic!("XS3_VOLUME defines {key}"))
        };

        Self {
            class: defined("class").to_owned(),
            persistent: defined("persistent") == "true",
            bytes: DecimalString::from(quota_bytes),
        }
    }
}

/// The deployment the command makes for a replica, and what the replica costs the hosting
/// account at most: its deposit, and the ceiling of its reserve, the price of the group times
/// `grace_reserve_blocks` (XS-15), since the price of the lease is known only after the bids.
#[derive(Debug, Clone, Serialize, ToSchema)]
#[schema(as = S3ReplicaDeployment)]
pub struct DeploymentPlan {
    /// The attribute the group requires, `capabilities/aura/xs3=true`.
    pub requirement: String,
    /// The one unit of the group: its count, CPU in millicores and memory in bytes, the chain's
    /// minimum.
    pub count: u32,
    pub cpu_millicores: u32,
    pub memory_bytes: DecimalString,
    pub volume: Volume,
    /// `--max-price`, as the chain writes it.
    pub price: String,
    /// The reclamation window the deployment asks for, in days.
    pub reclamation_days: u32,
    /// What the escrow of the deployment takes: the chain's least deposit.
    pub deposit: Coin,
    /// The most the declaration of the replica takes as its reserve.
    pub reserve_ceiling: Coin,
}

impl DeploymentPlan {
    pub fn of(quota_bytes: u64, price: MaxPrice, deposit: Coin, reserve_ceiling: Coin) -> Self {
        Self {
            requirement: format!("{}={}", XS3_CAPABILITY.0, XS3_CAPABILITY.1),
            count: 1,
            cpu_millicores: CPU_MILLICORES,
            memory_bytes: DecimalString::from(MEMORY_BYTES),
            volume: Volume::of_xs3(quota_bytes),
            price: price.text(),
            reclamation_days: u32::try_from(MIN_RECLAMATION_WINDOW.as_secs() / (24 * 60 * 60))
                .unwrap_or(u32::MAX),
            deposit,
            reserve_ceiling,
        }
    }
}

/// Which bid a replica takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wanted {
    /// The bid of the provider that was named.
    Named(String),
    /// The cheapest bid of a provider other than this one, the primary's (XS-16).
    Cheapest { except: String },
}

/// The price of a bid in atoms of `uact`: `None` for a price in another denomination or no
/// number, which `MsgDeclareReplica` would refuse (XS-12).
fn price_of(bid: &Bid) -> Option<u128> {
    bid.price
        .as_ref()
        .filter(|price| price.denom == ACT)
        .and_then(|price| price.amount.parse().ok())
}

/// Why `MsgDeclareReplica` would refuse the lease of `bid`, which `mb` then skips: a reclamation
/// window under 7 days, or none (XS-9), or a price that is not in `uact`.
pub fn undeclarable(bid: &Bid) -> Option<&'static str> {
    let window = bid_window(bid);

    if window < MIN_RECLAMATION_WINDOW {
        Some("a reclamation window under 7 days")
    } else if price_of(bid).is_none() {
        Some("a price that is not in uact")
    } else {
        None
    }
}

/// The bids a replica may take, the best first, and how many of those it wanted were skipped
/// because the declaration would refuse them: by price, then by the provider's address, so the
/// same bids give the same choice on every run.
pub fn candidates(bids: &[Bid], wanted: &Wanted) -> (Vec<Bid>, usize) {
    let provider_of = |bid: &Bid| bid.id.clone().unwrap_or_default().provider;
    let (mut taken, mut skipped) = (Vec::new(), 0);

    for bid in bids {
        let provider = provider_of(bid);
        let asked = match wanted {
            Wanted::Named(named) => provider == *named,
            Wanted::Cheapest { except } => provider != *except,
        };
        match (asked, undeclarable(bid)) {
            (false, _) => {}
            (true, Some(_)) => skipped += 1,
            (true, None) => taken.push(bid.clone()),
        }
    }
    taken.sort_by_key(|bid| (price_of(bid), provider_of(bid)));

    (taken, skipped)
}

#[cfg(test)]
mod tests {
    use aura_chain_sdk::aura::market::v1::BidId;

    use super::*;

    fn bid(provider: &str, price: u128, window_days: Option<i64>) -> Bid {
        Bid {
            id: Some(BidId {
                provider: provider.to_owned(),
                ..Default::default()
            }),
            price: Some(DecCoin {
                denom: ACT.to_owned(),
                amount: (price * 1_000_000_000_000_000_000).to_string(),
            }),
            reclamation_window: window_days.and_then(|days| {
                reclamation_of(Duration::from_secs(days.unsigned_abs() * 24 * 60 * 60)).min_window
            }),
            ..Default::default()
        }
    }

    /// The rows the chain measured (aura-node 316250d9, `app/xs3_replica_steps_gas_test.go`, after
    /// 78a30611): each constant is the row times 1.5, rounded up.
    #[test]
    fn the_gas_of_the_steps_is_the_chains_measured_rows_times_one_and_a_half() {
        // Deployments, one batch of n, volume 32 TiB: 173 532 at n = 1, 281 952 at 2, 932 490 at 8.
        for (replicas, measured) in [(1, 173_532), (2, 281_952), (8, 932_490)] {
            let assumed = Step::CreateDeployments.expected_gas(replicas, 20);

            assert_eq!(assumed, 100_000 + 163_000 * replicas);
            assert!(assumed * 2 >= measured * 3, "n = {replicas}");
        }
        // A lease: 213 422 with 0 losing bids, 285 457 with 1, 1 570 567 with 19.
        for (losing, measured) in [(0, 213_422), (1, 285_457), (19, 1_570_567)] {
            let assumed = Step::CreateLease.expected_gas(2, losing + 1);

            assert_eq!(assumed, 330_000 + 108_100 * losing);
            assert!(assumed * 2 >= measured * 3, "{losing} losing bids");
        }
        // A close: 160 698 with 0 open bids, 234 093 with 1, 1 617 006 with 20.
        for (open, measured) in [(0, 160_698), (1, 234_093), (20, 1_617_006)] {
            let assumed = Step::CloseDeployment.expected_gas(2, open);

            assert_eq!(assumed, 250_000 + 110_100 * open);
            assert!(assumed * 2 >= measured * 3, "{open} open bids");
        }
    }

    #[test]
    fn the_hash_of_xs_8_is_the_one_computed_outside_rust() {
        // printf 'aura/xs3/replica/v1\x00\x00\x00\x00\x00\x00\x00\x07' | shasum -a 256
        assert_eq!(
            hex::encode(deployment_hash(7)),
            "62389e4b47c3440d13e71d6a1ce8e2554d9351100237f8ed55c88800619efae4"
        );
    }

    #[test]
    fn a_bid_the_declaration_would_refuse_is_skipped_and_counted() {
        let bids = [
            bid("a", 1, Some(6)),
            bid("b", 3, Some(7)),
            bid("c", 2, None),
            bid("d", 3, Some(30)),
            bid("p", 1, Some(7)),
        ];

        let (taken, skipped) = candidates(
            &bids,
            &Wanted::Cheapest {
                except: "p".to_owned(),
            },
        );

        let providers: Vec<_> = taken
            .iter()
            .map(|bid| bid.id.clone().unwrap().provider)
            .collect();
        assert_eq!(
            (providers, skipped),
            (vec!["b".to_owned(), "d".to_owned()], 2)
        );
        let (named, skipped) = candidates(&bids, &Wanted::Named("a".to_owned()));
        assert_eq!((named.len(), skipped), (0, 1));
    }

    #[test]
    fn two_bids_at_one_price_go_by_the_lower_address_whatever_order_they_come_in() {
        // The chain's query gives the bids of an order by the address of the provider, but the
        // choice is the same on every run because it does not rest on that order.
        let wanted = Wanted::Cheapest {
            except: "p".to_owned(),
        };
        for bids in [
            [
                bid("c", 2, Some(7)),
                bid("b", 2, Some(7)),
                bid("a", 2, Some(7)),
            ],
            [
                bid("a", 2, Some(7)),
                bid("b", 2, Some(7)),
                bid("c", 2, Some(7)),
            ],
            [
                bid("b", 2, Some(7)),
                bid("c", 2, Some(7)),
                bid("a", 2, Some(7)),
            ],
        ] {
            let (taken, _) = candidates(&bids, &wanted);
            let providers: Vec<_> = taken
                .iter()
                .map(|bid| bid.id.clone().unwrap().provider)
                .collect();

            assert_eq!(providers, ["a", "b", "c"]);
        }
    }

    #[test]
    fn dseqs_differ_by_block_and_place_and_no_bucket_is_part_of_them() {
        let all = [dseq(100, 0), dseq(100, 1), dseq(101, 0)];
        let all: Vec<u64> = all.into_iter().map(Result::unwrap).collect();

        assert_eq!(
            all.iter().collect::<std::collections::BTreeSet<_>>().len(),
            3
        );
        assert_eq!(dseq(100, 1), Ok(100 << 8 | 1));
        assert!(dseq(1, 256).is_err() && dseq(1 << 56, 0).is_err());
    }
}
