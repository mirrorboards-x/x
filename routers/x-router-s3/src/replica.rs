//! What `mb` makes for each replica of a bucket (XS-8, XS-12, XS-13): the deployment of the fixed
//! group, the hash that names it a replica's, the lease that takes a provider's bid, the choice of
//! that bid, and the declaration of the replica (`MsgDeclareReplica`, with its reserve, XS-15).

use std::time::Duration;

use aura_chain_sdk::aura::base::attributes::v1::{Attribute, PlacementRequirements};
use aura_chain_sdk::aura::base::deposit::v1::{Deposit, Source};
use aura_chain_sdk::aura::base::resources::v1beta4::{
    Cpu, Gpu, Memory, ResourceValue, Resources, Storage,
};
use aura_chain_sdk::aura::deployment::v1::DeploymentId;
use aura_chain_sdk::aura::deployment::v1beta4::{GroupSpec, MsgCreateDeployment, ResourceUnit};
use aura_chain_sdk::aura::market::v1::BidId;
use aura_chain_sdk::aura::market::v1beta5::Bid;
use aura_chain_sdk::aura::xs3::v1::{LeaseId, MsgDeclareReplica, ReplicaMode};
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

/// The name of the group of the replica at `place`, 0 for the primary and then the backups in the
/// order of the request: `primary`, `backup-1`, `backup-2`, … The chain keeps no more of a
/// replica's place than this name, so a repeated `mb` matches the deployments of a bucket to the
/// places of its request by it.
pub fn place_name(place: usize) -> String {
    match place {
        0 => "primary".to_owned(),
        backup => format!("backup-{backup}"),
    }
}

/// The group of a replica (XS-12), named after its `place`: it requires the capability of XS3 and
/// nothing else, and has one unit of count 1 at the chain's minimum of CPU and memory, with one
/// persistent volume of class `xs3` of the quota's size, at the price. The GPU is there with no
/// units, which the chain's validation wants.
fn group(place: usize, quota_bytes: u64, price: MaxPrice) -> GroupSpec {
    GroupSpec {
        name: place_name(place),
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

/// The `MsgCreateDeployment` of the replica at `place` of bucket `bucket_id`, owned by the hosting
/// account, with the deposit paid from its balance and the reclamation window XS-12 asks for.
pub fn creation(
    owner: &str,
    dseq: u64,
    place: usize,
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
        groups: vec![group(place, quota_bytes, price)],
        hash: deployment_hash(bucket_id).into(),
        deposit: Some(Deposit {
            amount: Some(deposit.clone()),
            sources: vec![Source::Balance as i32],
        }),
        reclamation: Some(reclamation_of(MIN_RECLAMATION_WINDOW)),
    }
}

/// The lease of a bid, as the module `xs3` writes it in a replica and in a bucket's primary.
pub fn lease_of(bid: &BidId) -> LeaseId {
    LeaseId {
        owner: bid.owner.clone(),
        dseq: bid.dseq,
        gseq: bid.gseq,
        oseq: bid.oseq,
        provider: bid.provider.clone(),
        bseq: bid.bseq,
    }
}

/// The lease of `lease`, as the module `xs3` writes it: the same six fields of the market's.
pub fn lease_of_lease(lease: &aura_chain_sdk::aura::market::v1::LeaseId) -> LeaseId {
    LeaseId {
        owner: lease.owner.clone(),
        dseq: lease.dseq,
        gseq: lease.gseq,
        oseq: lease.oseq,
        provider: lease.provider.clone(),
        bseq: lease.bseq,
    }
}

/// The `MsgDeclareReplica` of the lease `lease` as a replica of bucket `bucket_id`, signed by the
/// hosting account `signer` through `MsgHostingExec` (ID-74): the mode `SYNC`, the only one of
/// stage 1a, and no replica it replaces.
pub fn declaration(signer: &str, bucket_id: u64, lease: LeaseId) -> MsgDeclareReplica {
    MsgDeclareReplica {
        signer: signer.to_owned(),
        bucket_id,
        lease: Some(lease),
        replaces: Some(LeaseId::default()),
        mode: ReplicaMode::Sync as i32,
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
