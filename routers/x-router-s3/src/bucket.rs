//! A bucket of XS3 and its replicas as the router's contract shows them, and the reads every
//! operation of the router makes the same way: the bucket of an address or a ref, the identity a
//! bucket belongs to, and the address that follows from the two.

use aura_chain_sdk::aura::identity::v1::{Custody as ChainCustody, Identity, QueryIdentityRequest};
use aura_chain_sdk::aura::xs3::v1::{
    Bucket as ChainBucket, ExpiryRule as ChainExpiryRule, LeaseId, Replica as ChainReplica,
    ReplicaMode as ChainReplicaMode, ReplicaState as ChainReplicaState,
};
use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{Coin, DecimalString, Failure};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::identity::{IDENTITY_BY_ID, IDENTITY_NOT_FOUND};
use x_ports::chain::subject::organization_of;
use x_ports::chain::xs3::failures::BUCKET_MISSING;
use x_ports::chain::xs3::{BucketRecord, bucket_by_address, bucket_by_ref};
use x_ports::chain::{ChainError, ChainRead};
use x_ports::clock::UnixTime;
use xs3_format::BucketTarget;

use crate::reference::{address_of_chain, bucket_target};

/// Who holds the key of a bucket's data (XS-54).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[schema(as = S3Custody)]
#[serde(rename_all = "snake_case")]
pub enum Custody {
    /// The key servers issue the key (XS-72).
    Platform,
    /// The organization's vault wraps the key for the recipients (XS-54).
    Owner,
}

/// The state of a bucket, as its replicas, term and flags give it (XS-10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3BucketState)]
#[serde(rename_all = "snake_case")]
pub enum BucketState {
    /// It has had no leader yet and so no data (`term` 0).
    New,
    /// It has a leading replica.
    Active,
    /// It had a leader and has none now: it takes reads only, since `read_only_since`.
    ReadOnly,
    /// Its owner deleted it: its replicas keep the data through the grace period.
    Deleted,
    /// It is a tombstone: the data and the key are gone.
    Destroyed,
}

/// A bucket in a list, and the head of a shown one.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3Bucket)]
pub struct Bucket {
    /// The bucket's number on the chain.
    pub id: DecimalString,
    /// The bucket's permanent identifier (XS-68), the letter `b` and 24 characters.
    pub r#ref: String,
    /// `<name>.<organization>` (XS-5), the name the bucket carries now.
    pub address: String,
    /// The identity the bucket belongs to, e.g. `acme` or `acme/agent`.
    pub identity: String,
    pub custody: Custody,
    /// Whether the replicas must run in a TEE (XS-30).
    pub require_tee: bool,
    pub state: BucketState,
    /// Whether the bucket belongs to the seller of its organization after a takeover (XS-57).
    pub stale: bool,
}

/// A lease: the deployment of a replica at a provider, in the form of the market's `LeaseID`.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3Lease)]
pub struct Lease {
    pub owner: String,
    pub dseq: DecimalString,
    pub gseq: u32,
    pub oseq: u32,
    pub provider: String,
    pub bseq: u32,
}

/// What a replica does (XS-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3ReplicaState)]
#[serde(rename_all = "snake_case")]
pub enum ReplicaState {
    /// It copies the bucket and catches up; it does not confirm writes.
    Learning,
    /// It has everything and confirms writes.
    Voting,
    /// It left the bucket and keeps its data read-only until `retained_until`.
    Retained,
}

impl ReplicaState {
    /// The state as a message says it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Learning => "learning",
            Self::Voting => "voting",
            Self::Retained => "retained",
        }
    }

    /// The state of a replica as the chain numbers it; `None` for one XS3 has not.
    pub fn of_chain(number: i32) -> Option<Self> {
        match ChainReplicaState::try_from(number) {
            Ok(ChainReplicaState::Learning) => Some(Self::Learning),
            Ok(ChainReplicaState::Voting) => Some(Self::Voting),
            Ok(ChainReplicaState::Retained) => Some(Self::Retained),
            _ => None,
        }
    }
}

/// How a replica takes part in the votes (XS-75).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[schema(as = S3ReplicaMode)]
#[serde(rename_all = "snake_case")]
pub enum ReplicaMode {
    Sync,
    Async,
}

impl ReplicaMode {
    /// The mode as a message says it.
    pub fn word(self) -> &'static str {
        match self {
            Self::Sync => "sync",
            Self::Async => "async",
        }
    }
}

/// A replica of a bucket.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3Replica)]
pub struct Replica {
    pub lease: Lease,
    /// The field has its own name: `state` is the bucket's, of another type.
    pub replica_state: ReplicaState,
    pub mode: ReplicaMode,
    /// Whether the replica is the one that leads the bucket (XS-11).
    pub leads: bool,
    /// The block height at which it last moved to `voting` (XS-7); 0 before.
    pub voting_since: DecimalString,
    /// When a retained replica deletes its data: the time it left plus the grace period (XS-7).
    pub retained_until: Option<String>,
    /// The lease this replica replaces, when it replaces one.
    pub replaces: Option<Lease>,
    /// The lease that replaced this one, when it was replaced.
    pub replaced_by: Option<Lease>,
    /// The reserve of the grace period its lease paid (XS-15).
    pub reserve: Coin,
}

/// How long and how many noncurrent versions the bucket keeps (XS-79's neighbour, XS-32).
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3Retention)]
pub struct Retention {
    /// 0 is no limit.
    pub noncurrent_versions: u32,
    /// 0 is no limit.
    pub noncurrent_days: u32,
}

/// A rule that expires the objects under a prefix (XS-79).
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3ExpiryRule)]
pub struct ExpiryRule {
    pub prefix: String,
    pub days: u32,
}

impl Custody {
    pub fn of_chain(custody: i32) -> Result<Self, Failure> {
        match ChainCustody::try_from(custody) {
            Ok(ChainCustody::Platform) => Ok(Self::Platform),
            Ok(ChainCustody::Owner) => Ok(Self::Owner),
            _ => Err(NODE_ANSWER_UNREADABLE.failure(format!(
                "the chain answered the custody {custody}, which XS3 has not"
            ))),
        }
    }
}

impl BucketState {
    /// The state of `bucket` (XS-10): a tombstone, a deleted bucket, one that had no leader yet,
    /// one that had and has none (the chain sets `read_only_since` exactly then), or an active one.
    ///
    /// A time of the chain that no chain gives is `node_answer_unreadable`.
    pub fn of(bucket: &ChainBucket) -> Result<Self, Failure> {
        Ok(if bucket.destroyed {
            Self::Destroyed
        } else if bucket.deleted {
            Self::Deleted
        } else if bucket.term == 0 {
            Self::New
        } else if read_only_since(bucket)?.is_some() {
            Self::ReadOnly
        } else {
            Self::Active
        })
    }
}

impl Bucket {
    /// The bucket of `record` of the identity `identity`, whose organization is the top-level
    /// part of its name.
    pub fn of_chain(record: &BucketRecord, identity: &Identity) -> Result<Self, Failure> {
        let organization = organization_of(&identity.name);
        // A name of the chain that is no label is the chain's fault, not a person's.
        let address = address_of_chain(&record.bucket.name, organization).map_err(|reason| {
            NODE_ANSWER_UNREADABLE.failure(format!(
                "the chain has the bucket {} of the identity {} with the name {:?}: {reason}",
                record.bucket.id, identity.name, record.bucket.name
            ))
        })?;

        Ok(Self {
            id: DecimalString::from(record.bucket.id),
            r#ref: record.bucket.r#ref.clone(),
            address: address.to_string(),
            identity: identity.name.clone(),
            custody: Custody::of_chain(record.bucket.custody)?,
            require_tee: record.bucket.require_tee,
            state: BucketState::of(&record.bucket)?,
            stale: record.stale,
        })
    }
}

impl Lease {
    /// The lease of `lease`, or `None` for the empty one the chain writes for "no lease".
    pub fn of_chain(lease: Option<&LeaseId>) -> Option<Self> {
        let lease = lease.filter(|lease| !lease.owner.is_empty())?;

        Some(Self {
            owner: lease.owner.clone(),
            dseq: DecimalString::from(lease.dseq),
            gseq: lease.gseq,
            oseq: lease.oseq,
            provider: lease.provider.clone(),
            bseq: lease.bseq,
        })
    }
}

impl Replica {
    pub fn of_chain(replica: ChainReplica, leader: Option<&LeaseId>) -> Result<Self, Failure> {
        let unreadable = |what: &str, number: i32| {
            NODE_ANSWER_UNREADABLE.failure(format!(
                "the chain answered the replica {what} {number}, which XS3 has not"
            ))
        };
        let state = ReplicaState::of_chain(replica.state)
            .ok_or_else(|| unreadable("state", replica.state))?;
        let mode = match ChainReplicaMode::try_from(replica.mode) {
            Ok(ChainReplicaMode::Sync) => ReplicaMode::Sync,
            Ok(ChainReplicaMode::Async) => ReplicaMode::Async,
            _ => return Err(unreadable("mode", replica.mode)),
        };
        let lease = Lease::of_chain(replica.lease.as_ref()).ok_or_else(|| {
            NODE_ANSWER_UNREADABLE.failure("the chain answered a replica without a lease")
        })?;
        let leads = leader.is_some_and(|leader| Some(leader) == replica.lease.as_ref());
        let voting_since = u64::try_from(replica.voting_since).map_err(|_| {
            NODE_ANSWER_UNREADABLE.failure(format!(
                "the chain answered the block height {} as the time a replica began to vote",
                replica.voting_since
            ))
        })?;

        Ok(Self {
            lease,
            replica_state: state,
            mode,
            leads,
            voting_since: DecimalString::from(voting_since),
            retained_until: retained_until(&replica)?.map(|time| time.to_string()),
            replaces: Lease::of_chain(replica.replaces.as_ref()),
            replaced_by: Lease::of_chain(replica.replaced_by.as_ref()),
            reserve: coin_of(replica.reserve)?,
        })
    }
}

impl Retention {
    pub fn of_chain(bucket: &ChainBucket) -> Self {
        let retention = bucket.retention.unwrap_or_default();

        Self {
            noncurrent_versions: retention.noncurrent_versions,
            noncurrent_days: retention.noncurrent_days,
        }
    }
}

impl ExpiryRule {
    pub fn of_chain(rule: &ChainExpiryRule) -> Self {
        Self {
            prefix: rule.prefix.clone(),
            days: rule.days,
        }
    }
}

/// A coin of the chain as the contract shows it; a coin the chain leaves empty is 0 of nothing.
pub fn coin_of(coin: Option<ChainCoin>) -> Result<Coin, Failure> {
    let coin = coin.unwrap_or_default();
    let amount = if coin.amount.is_empty() {
        "0"
    } else {
        &coin.amount
    };

    Ok(Coin {
        amount: DecimalString::parse(amount)
            .map_err(|problem| NODE_ANSWER_UNREADABLE.failure(problem))?,
        denom: coin.denom,
    })
}

/// A timestamp of the chain given as its seconds and nanoseconds: `None` for none and for the zero
/// time the chain writes for "never", and `node_answer_unreadable` for seconds before 1970 or
/// nanoseconds outside a second, which no chain gives.
pub fn time_of(timestamp: Option<(i64, i32)>) -> Result<Option<UnixTime>, Failure> {
    let Some((seconds, nanos)) = timestamp else {
        return Ok(None);
    };
    if seconds == 0 && nanos == 0 {
        return Ok(None);
    }
    let nanoseconds = u32::try_from(nanos)
        .ok()
        .filter(|nanoseconds| *nanoseconds < 1_000_000_000);
    match nanoseconds {
        Some(nanoseconds) if seconds >= 0 => Ok(Some(UnixTime {
            seconds,
            nanoseconds,
        })),
        _ => Err(NODE_ANSWER_UNREADABLE.failure(format!(
            "the chain answered the time {seconds} s {nanos} ns, which is no time of a block"
        ))),
    }
}

/// When the bucket became read-only (XS-10), `None` while it is not.
pub fn read_only_since(bucket: &ChainBucket) -> Result<Option<UnixTime>, Failure> {
    time_of(
        bucket
            .read_only_since
            .as_ref()
            .map(|time| (time.seconds, time.nanos)),
    )
}

/// When a retained replica deletes its data (XS-7), `None` for a replica that is not retained.
pub fn retained_until(replica: &ChainReplica) -> Result<Option<UnixTime>, Failure> {
    time_of(
        replica
            .retained_until
            .as_ref()
            .map(|time| (time.seconds, time.nanos)),
    )
}

/// The end of the grace of a bucket (XS-7, XS-10): the last moment a replica that left it keeps
/// its data, once every replica has left it. `None` while any replica still learns or votes, since
/// the bucket is then not in its grace, and when no replica is retained.
pub fn grace_ends_at(replicas: &[ChainReplica]) -> Result<Option<UnixTime>, Failure> {
    let on_the_move = |replica: &ChainReplica| {
        replica.state == ChainReplicaState::Learning as i32
            || replica.state == ChainReplicaState::Voting as i32
    };
    if replicas.iter().any(on_the_move) {
        return Ok(None);
    }
    let mut latest: Option<UnixTime> = None;
    for replica in replicas
        .iter()
        .filter(|replica| replica.state == ChainReplicaState::Retained as i32)
    {
        if let Some(until) = retained_until(replica)? {
            let later = latest.is_none_or(|latest| {
                (until.seconds, until.nanoseconds) > (latest.seconds, latest.nanoseconds)
            });
            if later {
                latest = Some(until);
            }
        }
    }

    Ok(latest)
}

/// The bucket a person named with `xs3://<target>`, by its address or its ref, from the chain, a
/// tombstone included for a ref, and `bucket_not_found` when the chain has none.
pub async fn bucket_named(chain: &ChainRead, argument: &str) -> Result<BucketRecord, Failure> {
    let found = match bucket_target(argument)? {
        BucketTarget::Address(address) => bucket_by_address(chain, &address.to_string()).await,
        BucketTarget::Ref(reference) => bucket_by_ref(chain, reference.as_str()).await,
    };

    found
        .map_err(Failure::from)?
        .ok_or_else(|| BUCKET_MISSING.failure(format!("the chain has no bucket {argument}")))
}

/// The identity `id`, a tombstone included, read from the chain.
pub async fn identity_of(chain: &ChainRead, id: u64) -> Result<Identity, Failure> {
    let query = QueryIdentityRequest { identity_id: id };
    let found = match chain.query(IDENTITY_BY_ID, &query).await {
        Ok(found) => found,
        Err(ChainError::Refused(refusal))
            if refusal.registered_in(&[IDENTITY_NOT_FOUND]).is_some() =>
        {
            return Err(NODE_ANSWER_UNREADABLE.failure(format!(
                "the chain has a bucket of the identity {id}, and no such identity"
            )));
        }
        Err(error) => return Err(error.into()),
    };

    found
        .identity
        .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no identity"))
}
