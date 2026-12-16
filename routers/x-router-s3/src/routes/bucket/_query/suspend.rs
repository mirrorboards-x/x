use aura_chain_sdk::aura::xs3::v1::{
    Bucket as ChainBucket, MsgSuspendReplica, Replica as ChainReplica,
    ReplicaMode as ChainReplicaMode, ReplicaState as ChainReplicaState,
};
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use prost::Name;
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, CallContext, Failure};
use x_ports::chain::ChainRead;
use x_ports::chain::xs3::replicas;

use crate::bucket::{BucketState, Lease, ReplicaMode, ReplicaState};
use crate::gas::ManagerStep;
use crate::managed;
use crate::manager::Manager;
use crate::routes::_query::mb::Warning;
use crate::routes::bucket::_query::update::{Costed, costed};
use crate::steps::{G2_NOTE, PlannedStep};

pub use crate::routes::bucket::_command::suspend::{Error, Request};

/// The replica the request names.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3SuspendedReplica)]
pub struct Target {
    pub lease: Lease,
    pub replica_state: ReplicaState,
    pub mode: ReplicaMode,
    /// Whether the replica is the leader of the bucket now (XS-11).
    pub leads: bool,
}

/// What the suspension leaves, as far as the chain's reads say: the chain changes the leader and
/// the term by its own rules, which the plan does not foresee.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3SuspendEffect)]
pub struct Effect {
    /// The replica's state after the transaction: learning, whatever it was (XS-23).
    pub replica_state: ReplicaState,
    /// The bucket's state after it: read-only when the replica is the last leading one.
    pub bucket_state: BucketState,
    /// The replicas that lead the bucket after it: voting in the mode sync, and in any mode with
    /// `min_copies` 1 (XS-11).
    pub leading_replicas: u32,
}

/// What the suspension does, as far as the chain's reads say.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketSuspendPlan)]
pub struct Response {
    /// A suspension is a signed transaction of the bucket's manager, so it asks the person.
    pub plan: PlanWithConsent,
    /// `<name>.<organization>` of the bucket.
    pub address: String,
    /// The identity the bucket belongs to, e.g. `acme/xyz`.
    pub identity: String,
    /// Who signs the `MsgSuspendReplica`, and how it is sent (XS-41).
    pub signer: Manager,
    /// The replica of the provider the request names.
    pub replica: Target,
    pub effect: Effect,
    pub transaction: PlannedStep,
    /// The risks the person confirms by confirming the plan: `bucket_becomes_read_only` and
    /// `writes_wait_for_a_second_copy`.
    pub warnings: Vec<Warning>,
}

/// What the plan and the command share.
pub(crate) struct Planned {
    pub plan: Response,
    pub message: MsgSuspendReplica,
    /// The gas a simulation must not exceed.
    pub bound: u64,
}

/// Whether `replica` leads `bucket` (`isLeading`, XS-11): voting in the mode sync, and in a bucket
/// of `min_copies` 1 in the mode async too.
pub(crate) fn leads_the_bucket(bucket: &ChainBucket, replica: &ChainReplica) -> bool {
    replica.state == ChainReplicaState::Voting as i32
        && (replica.mode == ChainReplicaMode::Sync as i32 || bucket.min_copies == 1)
}

/// The plan of `s3 bucket suspend`: the replica of the provider, which must be voting
/// (`ErrReplicaState`), and what its suspension leaves: whether the bucket still has a leading
/// replica, and when it has none the refusal `last_leading_replica` unless the request allows the
/// bucket to be read-only. The manager may suspend the last leading replica (XS-23), so the chain
/// takes it; it is `x` that asks first.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let provider = Address::parse(&request.provider).map_err(|problem| Error::ProviderInvalid {
        reason: format!("--provider: {problem}"),
    })?;
    let managed = managed::read(
        context,
        chain,
        &request.bucket,
        MsgSuspendReplica::type_url(),
    )
    .await?;
    let address = managed.identified.address.clone();
    let held = &managed.identified.record.bucket;
    let on_chain = replicas(chain, held.id).await.map_err(Failure::from)?;
    let named = provider.to_string();
    let of_provider: Vec<&ChainReplica> = on_chain
        .iter()
        .filter(|replica| {
            replica
                .lease
                .as_ref()
                .is_some_and(|lease| lease.provider == named)
        })
        .collect();
    // A provider may hold a retained replica besides an active one: the voting one is the target,
    // then the learning one, whose state the refusal names.
    let replica = [
        ChainReplicaState::Voting,
        ChainReplicaState::Learning,
        ChainReplicaState::Retained,
    ]
    .into_iter()
    .find_map(|state| {
        of_provider
            .iter()
            .find(|replica| replica.state == state as i32)
            .copied()
    })
    .or(of_provider.first().copied())
    .ok_or_else(|| Error::ReplicaNotFound {
        address: address.clone(),
        provider: named.clone(),
    })?;
    let leader = held.leader.clone().filter(|lease| !lease.owner.is_empty());
    let shown = crate::bucket::Replica::of_chain(replica.clone(), leader.as_ref())?;
    if shown.replica_state != ReplicaState::Voting {
        return Err(Error::ReplicaNotVoting {
            address,
            provider: named,
            state: shown.replica_state.word().to_owned(),
        }
        .into());
    }

    // The bucket after the suspension: the replica is learning, so it leads no more. The bucket
    // is read-only when it had a leader (term above 0) and loses its last leading replica
    // (`settleReadOnly`); one that is read-only already stays so.
    let leading_after = on_chain
        .iter()
        .filter(|other| other.lease != replica.lease && leads_the_bucket(held, other))
        .count();
    let was_leading = leads_the_bucket(held, replica);
    let becomes_read_only = held.term > 0 && was_leading && leading_after == 0;
    if becomes_read_only && !request.read_only {
        return Err(Error::LastLeadingReplica {
            address,
            provider: named,
        }
        .into());
    }
    let bucket_state = if becomes_read_only {
        BucketState::ReadOnly
    } else {
        BucketState::of(held)?
    };

    let lease = replica.lease.clone().unwrap_or_default();
    let message = MsgSuspendReplica {
        signer: managed.signer.signer.clone(),
        bucket_id: held.id,
        lease: Some(lease),
    };
    let Costed {
        bound,
        estimate,
        key,
    } = costed(
        context,
        chain,
        &managed.signer,
        ManagerStep::SuspendReplica,
        u64::try_from(on_chain.len()).unwrap_or(u64::MAX),
    )
    .await
    .map_err(Error::from_costs)?;

    // With min_copies 2 the leader confirms no write on one copy: a bucket with a leader that
    // keeps fewer than two replicas voting in the mode sync waits for the suspended one to return
    // or for a new backup (XS-23, XS-75).
    let sync_voting_after = on_chain
        .iter()
        .filter(|other| {
            other.lease != replica.lease
                && other.state == ChainReplicaState::Voting as i32
                && other.mode == ChainReplicaMode::Sync as i32
        })
        .count();
    let write_stall = held.term > 0
        && !becomes_read_only
        && held.min_copies == 2
        && shown.mode == ReplicaMode::Sync
        && sync_voting_after < 2;
    let mut warnings = Vec::new();
    if becomes_read_only {
        warnings.push(Warning {
            code: "bucket_becomes_read_only".to_owned(),
            text: "the bucket takes reads only after the suspension and confirms no write: the \
                   chain refuses a server's certificate in a read-only bucket, so only `x s3 \
                   bucket recover` by the manager ends it (XS-11, XS-24)"
                .to_owned(),
        });
    }
    if write_stall {
        warnings.push(Warning {
            code: "writes_wait_for_a_second_copy".to_owned(),
            text: format!(
                "with min_copies 2 the bucket keeps {sync_voting_after} replica(s) voting in the \
                 mode sync after the suspension, and the leader confirms no write on one copy \
                 (XS-23, XS-75): writes wait until the replica returns or a new backup is added; a \
                 confirmed write is not lost"
            ),
        });
    }

    let afterwards = if becomes_read_only {
        "and it stays learning: the chain takes no certificate of a server in a read-only \
         bucket, so only `x s3 bucket recover` ends the read-only state"
    } else {
        "and it is voting again when its server confirms it again, which the manager's message \
         does not trigger and this command does not wait for"
    };
    let mut steps = vec![format!(
        "suspend the replica of the provider {named} of the bucket {address} of the identity {}, \
         now voting in the mode {} (XS-23), with MsgSuspendReplica, a plain transaction, not of \
         the hosting account (XS-41): its signer is the active key {} of the identity, {}; the \
         replica goes back to learning and keeps when it began to vote, {afterwards}; no \
         deposit, reserve or escrow moves; the acting key `{}` ({}) signs it through the call's \
         signer, asking at most {} gas for a fee of at most {} {} ({G2_NOTE})",
        managed.identified.identity.name,
        shown.mode.word(),
        managed.signer.signer,
        managed.signer.describe(),
        key.label,
        key.address(),
        estimate.gas_wanted(),
        estimate.fee().amount,
        estimate.fee().denom,
    )];
    steps.push(if becomes_read_only {
        "the replica is the last leading replica of the bucket, so the bucket becomes read-only \
         (--read-only): it takes reads only and confirms no write; the chain refuses a server's \
         certificate in a read-only bucket (XS-11, XS-24), so only the manager's `x s3 bucket \
         recover` ends it, after a freshness window of 30 s from the block of the suspension"
            .to_owned()
    } else {
        let case = if held.term == 0 {
            "the bucket has no leader yet (term 0), so it does not become read-only".to_owned()
        } else if held.read_only_since.is_some() {
            "the bucket is read-only already, and the suspension leaves it so".to_owned()
        } else if !was_leading {
            format!(
                "the replica does not lead (voting in the mode async in a bucket of min_copies \
                 2), and {leading_after} replica(s) lead the bucket as before, so it does not \
                 become read-only"
            )
        } else {
            format!(
                "the bucket keeps {leading_after} leading replica(s) after the suspension, so it \
                 does not become read-only"
            )
        };
        if request.read_only {
            format!("--read-only changes nothing here: {case}")
        } else {
            case
        }
    });
    let transaction = PlannedStep::of(ManagerStep::SuspendReplica, &estimate)?;
    let plan = Response {
        plan: PlanWithConsent::new(steps),
        address: managed.identified.address.clone(),
        identity: managed.identified.identity.name.clone(),
        signer: managed.signer,
        replica: Target {
            lease: shown.lease,
            replica_state: shown.replica_state,
            mode: shown.mode,
            leads: shown.leads,
        },
        effect: Effect {
            replica_state: ReplicaState::Learning,
            bucket_state,
            leading_replicas: u32::try_from(leading_after).unwrap_or(u32::MAX),
        },
        transaction,
        warnings,
    };

    Ok(Planned {
        plan,
        message,
        bound,
    })
}

/// The plan of `s3 bucket suspend`: what the command would do and what it needs, from the chain's
/// reads; the person confirms it, and the command refuses a plan that changed (`plan_changed`).
#[operation(
    summary = "Plan the suspension of a replica of a bucket",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &crate::ports::S3PortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &request).await?.plan)
}
