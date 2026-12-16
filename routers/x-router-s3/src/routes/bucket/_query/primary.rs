use aura_chain_sdk::aura::xs3::v1::MsgUpdateBucket;
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use prost::Name;
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{Address, CallContext, Failure};
use x_ports::chain::ChainRead;
use x_ports::chain::xs3::replicas;

use crate::bucket::{Lease, Replica, ReplicaMode, ReplicaState};
use crate::gas::ManagerStep;
use crate::managed;
use crate::manager::Manager;
use crate::routes::bucket::_query::update::{
    Costed, Settings, costed, update_message, why_unusable_as_primary,
};
use crate::settings::Settings as Wanted;
use crate::steps::{G2_NOTE, PlannedStep};

pub use crate::routes::bucket::_command::primary::{Error, Request};

/// The replica the request names.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3PrimaryReplica)]
pub struct Target {
    pub lease: Lease,
    pub replica_state: ReplicaState,
    pub mode: ReplicaMode,
}

/// What the change of the primary does, as far as the chain's reads say.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketPrimaryPlan)]
pub struct Response {
    /// A change of the primary is a signed transaction of the bucket's manager, so it asks the
    /// person.
    pub plan: PlanWithConsent,
    /// `<name>.<organization>` of the bucket.
    pub address: String,
    /// The identity the bucket belongs to, e.g. `acme/xyz`.
    pub identity: String,
    /// Who signs the `MsgUpdateBucket`, and how it is sent: as `bucket update` sends it (XS-41).
    pub signer: Manager,
    /// The replica of the provider the request names, which becomes the primary.
    pub replica: Target,
    /// The settings as the chain holds them now, the old primary among them.
    pub before: Settings,
    /// The settings after the change: the same, and the new primary.
    pub after: Settings,
    pub transaction: PlannedStep,
}

/// What the plan and the command share.
pub(crate) struct Planned {
    pub plan: Response,
    pub message: MsgUpdateBucket,
    /// The gas a simulation must not exceed.
    pub bound: u64,
}

/// The plan of `s3 bucket primary`: the replica of the provider, checked as the keeper checks a
/// primary (`ErrReplicaNotFound`, `ErrReplicaState`, `ErrReplicaMode`), and the settings of the
/// bucket as the chain holds them with only the primary replaced. The state of the old primary
/// does not matter: the command replaces it.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    let provider = Address::parse(&request.provider).map_err(|problem| Error::ProviderInvalid {
        reason: format!("--provider: {problem}"),
    })?;
    let managed =
        managed::read(context, chain, &request.bucket, MsgUpdateBucket::type_url()).await?;
    let address = managed.identified.address.clone();
    let held = &managed.identified.record.bucket;
    let on_chain = replicas(chain, held.id).await.map_err(Failure::from)?;
    let named = provider.to_string();
    let unusable = |why: String| Error::PrimaryUnusable {
        address: address.clone(),
        provider: named.clone(),
        why,
    };
    let of_provider: Vec<_> = on_chain
        .iter()
        .filter(|replica| {
            replica
                .lease
                .as_ref()
                .is_some_and(|lease| lease.provider == named)
        })
        .collect();
    // A provider may hold a retained replica besides an active one: the usable one is the target.
    let replica = of_provider
        .iter()
        .find(|replica| why_unusable_as_primary(replica).is_none())
        .or(of_provider.first())
        .copied()
        .ok_or_else(|| unusable("it has no replica of that provider".to_owned()))?;
    if let Some(why) = why_unusable_as_primary(replica) {
        return Err(unusable(why).into());
    }
    let lease = replica.lease.clone().unwrap_or_default();
    if held.primary.as_ref() == Some(&lease) {
        return Err(Error::AlreadyPrimary {
            address,
            provider: named,
        }
        .into());
    }

    let shown = Replica::of_chain(replica.clone(), None)?;
    let target = Target {
        lease: shown.lease,
        replica_state: shown.replica_state,
        mode: shown.mode,
    };
    let before = Wanted::of_chain(held);
    let message = update_message(&managed.signer.signer, held, &before, Some(lease.clone()));
    let Costed {
        bound,
        estimate,
        key,
    } = costed(
        context,
        chain,
        &managed.signer,
        u64::try_from(on_chain.len()).unwrap_or(u64::MAX),
    )
    .await
    .map_err(Error::from_costs)?;

    let mut after_chain = before.applied_to(held);
    after_chain.primary = Some(lease.clone());
    let steps = vec![
        format!(
            "set the primary of the bucket {address} of the identity {} to the replica of the \
             provider {named}, now {} in the mode {}, with MsgUpdateBucket, a plain transaction, \
             not of the hosting account (XS-41): its signer is the active key {} of the identity, \
             {}; it replaces every setting at once and carries the settings as the chain holds \
             them now, with only the primary replaced, and it has no compare-and-set, so a \
             manager's update that lands between this read and the send is overwritten; the \
             acting key `{}` ({}) signs it through the call's signer, asking at most {} gas for \
             a fee of at most {} {} ({G2_NOTE})",
            managed.identified.identity.name,
            format!("{:?}", target.replica_state).to_lowercase(),
            format!("{:?}", target.mode).to_lowercase(),
            managed.signer.signer,
            managed.signer.describe(),
            key.label,
            key.address(),
            estimate.gas_wanted(),
            estimate.fee().amount,
            estimate.fee().denom,
        ),
        format!(
            "primary {} -> {}",
            primary_text(held.primary.as_ref()),
            primary_text(Some(&lease))
        ),
    ];
    let transaction = PlannedStep::of(ManagerStep::UpdateSettings, &estimate)?;
    let plan = Response {
        plan: PlanWithConsent::new(steps),
        address,
        identity: managed.identified.identity.name.clone(),
        signer: managed.signer,
        replica: target,
        before: Settings::of_chain(held)?,
        after: Settings::of_chain(&after_chain)?,
        transaction,
    };

    Ok(Planned {
        plan,
        message,
        bound,
    })
}

fn primary_text(lease: Option<&aura_chain_sdk::aura::xs3::v1::LeaseId>) -> String {
    match lease.filter(|lease| !lease.owner.is_empty()) {
        Some(lease) => format!(
            "{}/{}/{}/{}/{}",
            lease.owner, lease.dseq, lease.gseq, lease.oseq, lease.provider
        ),
        None => "none".to_owned(),
    }
}

/// The plan of `s3 bucket primary`: what the command would do and what it needs, from the chain's
/// reads; the person confirms it, and the command refuses a plan that changed (`plan_changed`).
#[operation(
    summary = "Plan the change of the primary replica of a bucket",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &crate::ports::S3PortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &request).await?.plan)
}
