use std::time::Duration;

use aura_chain_sdk::aura::xs3::v1::{
    Bucket as ChainBucket, LeaseId, MsgUpdateBucket, Replica as ChainReplica,
    ReplicaMode as ChainReplicaMode, ReplicaState as ChainReplicaState,
};
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use prost::Name;
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{CallContext, Failure, NamedKey};
use x_ports::chain::xs3::replicas;
use x_ports::chain::{ChainRead, Estimate};
use x_ports::clock::UnixTime;

use crate::bucket::{ExpiryRule, Lease, Retention};
use crate::gas::{ManagerStep, Path};
use crate::managed;
use crate::manager::Manager;
use crate::routes::_query::mb::Warning;
use crate::settings::{self, Invalid, Settings as Wanted, parse_expiry};
use crate::steps::{CostRefusal, G2_NOTE, PlannedStep, check_costs};

pub use crate::routes::bucket::_command::update::{Error, Request};

/// The settings of a bucket, as `MsgUpdateBucket` replaces them.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketSettings)]
pub struct Settings {
    pub retention: Retention,
    pub min_copies: u32,
    pub append_only_prefixes: Vec<String>,
    pub expiry: Vec<ExpiryRule>,
    pub notification_prefixes: Vec<String>,
    /// The lease of the primary replica, which the update sends as the chain holds it, since the
    /// message replaces it too; `null` when none is set.
    pub primary: Option<Lease>,
}

impl Settings {
    pub fn of_chain(bucket: &ChainBucket) -> Result<Self, Failure> {
        Ok(Self {
            retention: Retention::of_chain(bucket),
            min_copies: bucket.min_copies,
            append_only_prefixes: bucket.append_only_prefixes.clone(),
            expiry: bucket.expiry.iter().map(ExpiryRule::of_chain).collect(),
            notification_prefixes: bucket.notification_prefixes.clone(),
            primary: Lease::of_chain(bucket.primary.as_ref()),
        })
    }
}

/// One setting the update changes.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketChange)]
pub struct Change {
    /// The field of `MsgUpdateBucket`, e.g. `expiry`.
    pub field: String,
    pub from: String,
    pub to: String,
}

/// What the update does, as far as the chain's reads say.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketUpdatePlan)]
pub struct Response {
    /// A change of settings is a signed transaction of the bucket's manager, so it asks the person.
    pub plan: PlanWithConsent,
    /// `<name>.<organization>` of the bucket.
    pub address: String,
    /// The identity the bucket belongs to, e.g. `acme/xyz`.
    pub identity: String,
    /// Who signs the `MsgUpdateBucket`, and how it is sent: the active key of the bucket's
    /// identity signs it, itself or through its `authz` grant (XS-41).
    pub signer: Manager,
    /// The settings the request changes; the others stay as the chain holds them.
    pub changes: Vec<Change>,
    /// The settings as the chain holds them now: each list before the update.
    pub before: Settings,
    /// The settings after the update.
    pub after: Settings,
    pub transaction: PlannedStep,
    pub warnings: Vec<Warning>,
}

/// What the plan and the command share.
pub(crate) struct Planned {
    pub plan: Response,
    pub message: MsgUpdateBucket,
    /// The gas a simulation must not exceed.
    pub bound: u64,
}

fn lease_text(lease: &LeaseId) -> String {
    format!(
        "{}/{}/{}/{}/{}",
        lease.owner, lease.dseq, lease.gseq, lease.oseq, lease.provider
    )
}

fn shown(list: &[String]) -> String {
    format!("[{}]", list.join(", "))
}

fn shown_expiry(list: &[(String, u32)]) -> String {
    shown(
        &list
            .iter()
            .map(|(prefix, days)| format!("{prefix}:{days}"))
            .collect::<Vec<_>>(),
    )
}

/// The `MsgUpdateBucket` that replaces the settings of `held` by `after`, with `primary`.
pub(crate) fn update_message(
    signer: &str,
    held: &ChainBucket,
    after: &Wanted,
    primary: Option<LeaseId>,
) -> MsgUpdateBucket {
    MsgUpdateBucket {
        signer: signer.to_owned(),
        bucket_id: held.id,
        retention: Some(aura_chain_sdk::aura::xs3::v1::Retention {
            noncurrent_versions: after.noncurrent_versions,
            noncurrent_days: after.noncurrent_days,
        }),
        min_copies: after.min_copies,
        append_only_prefixes: after.append_only_prefixes.clone(),
        expiry: after
            .expiry
            .iter()
            .map(|(prefix, days)| aura_chain_sdk::aura::xs3::v1::ExpiryRule {
                prefix: prefix.clone(),
                days: *days,
            })
            .collect(),
        notification_prefixes: after.notification_prefixes.clone(),
        primary,
    }
}

/// What the plan of a message of the bucket's manager needs of its cost: the bound, the estimate at
/// the bound and the acting key.
pub(crate) struct Costed<'a> {
    pub bound: u64,
    pub estimate: Estimate,
    pub key: &'a NamedKey,
}

/// Why a message of the bucket's manager cannot be afforded.
pub(crate) enum Unaffordable {
    Costs(CostRefusal),
    GrantExpiresTooSoon {
        grant: String,
        expires: String,
        until: String,
        run: u64,
    },
    Failed(Failure),
}

impl From<Failure> for Unaffordable {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure)
    }
}

impl From<x_ports::chain::ChainError> for Unaffordable {
    fn from(error: x_ports::chain::ChainError) -> Self {
        Self::Failed(Failure::from(error))
    }
}

/// The bound of `step`, the transaction of the message `signer` sends, through `signer`, its
/// estimate, and the checks of the plan: the block's gas, the fee of the acting key, and a grant the
/// message goes through outlasting the command (one transaction and its block).
pub(crate) async fn costed<'a>(
    context: &'a CallContext,
    chain: &ChainRead,
    signer: &Manager,
    step: ManagerStep,
    replicas_count: u64,
) -> Result<Costed<'a>, Unaffordable> {
    let path = signer.path();
    let bound = step.expected_gas(path, replicas_count);
    let estimate = chain.estimate_of_gas_wanted(bound)?;
    let key = context.required_acting_key()?;
    if let Some(refusal) = check_costs(chain, &key.acting_address(), &[(step, &estimate)]).await? {
        return Err(Unaffordable::Costs(refusal));
    }
    if let (Path::Exec, Some(expires)) = (path, signer.grant_expires()) {
        let run: Duration = chain.limits().block_wait;
        let now = chain.last_block_time().await?;
        let until = UnixTime {
            seconds: now
                .seconds
                .saturating_add(i64::try_from(run.as_secs()).unwrap_or(i64::MAX)),
            nanoseconds: now.nanoseconds,
        };
        if expires <= until {
            return Err(Unaffordable::GrantExpiresTooSoon {
                grant: format!(
                    "{} from {} to {}",
                    signer.url(),
                    signer.signer,
                    key.address()
                ),
                expires: expires.to_string(),
                until: until.to_string(),
                run: run.as_secs(),
            });
        }
    }

    Ok(Costed {
        bound,
        estimate,
        key,
    })
}

/// Why `replica` is no replica the chain takes as a primary (`ErrReplicaState`, `ErrReplicaMode`):
/// it is LEARNING or VOTING, and in the mode SYNC. `None` when it is one.
pub(crate) fn why_unusable_as_primary(replica: &ChainReplica) -> Option<String> {
    let state = match ChainReplicaState::try_from(replica.state) {
        Ok(ChainReplicaState::Learning) => "learning",
        Ok(ChainReplicaState::Voting) => "voting",
        Ok(ChainReplicaState::Retained) => "retained",
        _ => "of a state XS3 has not",
    };
    let mode = match ChainReplicaMode::try_from(replica.mode) {
        Ok(ChainReplicaMode::Sync) => "sync",
        Ok(ChainReplicaMode::Async) => "async",
        _ => "of a mode XS3 has not",
    };
    if replica.state != ChainReplicaState::Learning as i32
        && replica.state != ChainReplicaState::Voting as i32
    {
        return Some(format!(
            "a replica that is neither learning nor voting (it is {state}, in the mode {mode})"
        ));
    }
    (replica.mode != ChainReplicaMode::Sync as i32)
        .then(|| format!("a replica in the mode {mode} (it is {state})"))
}

/// The plan of `s3 bucket update`: the settings of the bucket as the chain holds them, changed by
/// what the request gives, checked as the keeper checks them (`ValidateSettings`, `UpdateBucket`)
/// and by the rule of `x` for `runs/`, before anything is signed.
pub(crate) async fn planned(
    context: &CallContext,
    chain: &ChainRead,
    request: &Request,
) -> Result<Planned, Refused<Error>> {
    for (list, given, cleared) in [
        (
            "the append-only prefixes",
            !request.append_only_prefix.is_empty(),
            request.clear_append_only_prefixes,
        ),
        (
            "the expiry rules",
            !request.expiry.is_empty(),
            request.clear_expiry,
        ),
        (
            "the notification prefixes",
            !request.notification_prefix.is_empty(),
            request.clear_notification_prefixes,
        ),
    ] {
        if given && cleared {
            return Err(Error::ListGivenAndCleared {
                list: list.to_owned(),
            }
            .into());
        }
    }
    let given = request.noncurrent_versions.is_some()
        || request.noncurrent_days.is_some()
        || request.min_copies.is_some()
        || !request.append_only_prefix.is_empty()
        || !request.expiry.is_empty()
        || !request.notification_prefix.is_empty()
        || request.clear_append_only_prefixes
        || request.clear_expiry
        || request.clear_notification_prefixes;
    if !given {
        return Err(Error::NothingToUpdate.into());
    }
    let expiry = request
        .expiry
        .iter()
        .map(|rule| parse_expiry(rule))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|reason| Error::ExpiryInvalid { reason })?;
    // The rule of `x` for `runs/` needs no chain: it is refused before the chain is asked.
    if let Some(Invalid::ExpiryTooShort { prefix, days }) = settings::too_short(&expiry) {
        return Err(Error::ExpiryTooShort { prefix, days }.into());
    }

    let managed =
        managed::read(context, chain, &request.bucket, MsgUpdateBucket::type_url()).await?;
    let held = &managed.identified.record.bucket;
    let before = Wanted::of_chain(held);
    let mut after = before.clone();
    if let Some(versions) = request.noncurrent_versions {
        after.noncurrent_versions = versions;
    }
    if let Some(days) = request.noncurrent_days {
        after.noncurrent_days = days;
    }
    if let Some(copies) = request.min_copies {
        after.min_copies = copies;
    }
    if request.clear_append_only_prefixes {
        after.append_only_prefixes.clear();
    } else if !request.append_only_prefix.is_empty() {
        after
            .append_only_prefixes
            .clone_from(&request.append_only_prefix);
    }
    if request.clear_expiry {
        after.expiry.clear();
    } else if !expiry.is_empty() {
        after.expiry = expiry;
    }
    if request.clear_notification_prefixes {
        after.notification_prefixes.clear();
    } else if !request.notification_prefix.is_empty() {
        after
            .notification_prefixes
            .clone_from(&request.notification_prefix);
    }
    after.validate().map_err(|invalid| match invalid {
        Invalid::ExpiryTooShort { prefix, days } => Error::ExpiryTooShort { prefix, days },
        Invalid::Settings(reason) => Error::SettingsInvalid { reason },
    })?;
    // Settings equal to the bucket's own change nothing, and a transaction that changes nothing
    // is no reason to sign one.
    if after == before {
        return Err(Error::NothingToUpdate.into());
    }

    // `UpdateBucket`: `min_copies` changes only while the bucket is not read-only and still has a
    // leading replica after the change (XS-11, `ErrNoLeadingReplica`).
    let on_chain = replicas(chain, held.id).await.map_err(Failure::from)?;
    if after.min_copies != before.min_copies {
        let leading = on_chain.iter().any(|replica| {
            replica.state == ChainReplicaState::Voting as i32
                && (replica.mode == ChainReplicaMode::Sync as i32 || after.min_copies == 1)
        });
        if held.read_only_since.is_some() || (held.term > 0 && !leading) {
            return Err(Error::BucketWouldBeReadOnly {
                reason: format!(
                    "the bucket {} would be read-only with min_copies {}: it has no leading \
                     replica (a replica voting in the mode sync, or in any mode with min_copies 1) \
                     after the change, or is read-only already (XS-11)",
                    managed.identified.address, after.min_copies
                ),
            }
            .into());
        }
    }

    let primary = held.primary.clone().filter(|lease| !lease.owner.is_empty());
    // `UpdateBucket` sends the primary again: it is a replica LEARNING or VOTING in the mode SYNC.
    if let Some(lease) = &primary {
        let named = lease_text(lease);
        let why = match on_chain
            .iter()
            .find(|replica| replica.lease.as_ref() == Some(lease))
        {
            None => Some("no replica of the bucket".to_owned()),
            Some(replica) => why_unusable_as_primary(replica),
        };
        if let Some(why) = why {
            return Err(Error::PrimaryUnusable {
                address: managed.identified.address.clone(),
                primary: named,
                why,
            }
            .into());
        }
    }
    let message = update_message(
        &managed.signer.signer,
        held,
        &after,
        Some(primary.unwrap_or_default()),
    );

    let replicas_count = u64::try_from(on_chain.len()).unwrap_or(u64::MAX);
    let costed = costed(
        context,
        chain,
        &managed.signer,
        ManagerStep::UpdateSettings,
        replicas_count,
    )
    .await
    .map_err(Error::from_costs)?;
    let Costed {
        bound,
        estimate,
        key,
    } = costed;

    let mut changes = Vec::new();
    let mut change = |field: &str, from: String, to: String| {
        if from != to {
            changes.push(Change {
                field: field.to_owned(),
                from,
                to,
            });
        }
    };
    change(
        "noncurrent_versions",
        before.noncurrent_versions.to_string(),
        after.noncurrent_versions.to_string(),
    );
    change(
        "noncurrent_days",
        before.noncurrent_days.to_string(),
        after.noncurrent_days.to_string(),
    );
    change(
        "min_copies",
        before.min_copies.to_string(),
        after.min_copies.to_string(),
    );
    change(
        "append_only_prefixes",
        shown(&before.append_only_prefixes),
        shown(&after.append_only_prefixes),
    );
    change(
        "expiry",
        shown_expiry(&before.expiry),
        shown_expiry(&after.expiry),
    );
    change(
        "notification_prefixes",
        shown(&before.notification_prefixes),
        shown(&after.notification_prefixes),
    );

    let mut warnings = Vec::new();
    if before.min_copies == 1 && after.min_copies == 2 {
        warnings.push(Warning {
            code: "min_copies_raised".to_owned(),
            text: "with min_copies 2 the full guarantee of two copies covers only the writes \
                   confirmed more than 30 seconds after the change lands: a write confirmed in \
                   the first 30 seconds after the change may lie on one copy only (XS-9)"
                .to_owned(),
        });
    }
    if before.min_copies == 2 && after.min_copies == 1 {
        // XS-39 and XS-75 (xs3-spec 38cbef9, eb2ce56): a write committed at 2 copies may be cut by
        // the ordinary orphaning of an ASYNC leader that gives up its tail (N2 of XS-76) after a
        // change of leader or a restore by the manager (XS-24), and land under `.xs3-recovered/`.
        // It applies to every bucket.
        warnings.push(Warning {
            code: "min_copies_lowered".to_owned(),
            text: "with min_copies 1, after a change of leader or a restore by the manager \
                   (XS-75, XS-76, XS-24) a write that was confirmed may disappear from its stream \
                   or key and land under `.xs3-recovered/`"
                .to_owned(),
        });
    }
    let steps = vec![
        format!(
            "update the settings of the bucket {} of the identity {} with MsgUpdateBucket, a plain \
             transaction, not of the hosting account (XS-41): its signer is the active key {} of \
             the identity, {}; it replaces every setting at once and carries the settings the \
             request does not give, and the primary, as the chain holds them now, and it has no \
             compare-and-set, so a manager's update that lands between this read and the send is \
             overwritten; the acting key `{}` ({}) signs it through the call's signer, asking at \
             most {} gas for a fee of at most {} {} ({G2_NOTE})",
            managed.identified.address,
            managed.identified.identity.name,
            managed.signer.signer,
            managed.signer.describe(),
            key.label,
            key.address(),
            estimate.gas_wanted(),
            estimate.fee().amount,
            estimate.fee().denom,
        ),
        format!(
            "changes: {}",
            changes
                .iter()
                .map(|change| format!("{} {} -> {}", change.field, change.from, change.to))
                .collect::<Vec<_>>()
                .join("; ")
        ),
    ];
    let transaction = PlannedStep::of(ManagerStep::UpdateSettings, &estimate)?;
    let mut after_chain = after.applied_to(held);
    after_chain.primary = Some(message.primary.clone().unwrap_or_default());
    let plan = Response {
        plan: PlanWithConsent::new(steps),
        address: managed.identified.address.clone(),
        identity: managed.identified.identity.name.clone(),
        signer: managed.signer,
        changes,
        before: Settings::of_chain(held)?,
        after: Settings::of_chain(&after_chain)?,
        transaction,
        warnings,
    };

    Ok(Planned {
        plan,
        message,
        bound,
    })
}

/// The plan of `s3 bucket update`: what the command would do and what it needs, from the chain's
/// reads; the person confirms it, and the command refuses a plan that changed (`plan_changed`).
#[operation(
    summary = "Plan the update of the settings of a bucket",
    identity = "required"
)]
pub async fn handler(
    context: &CallContext,
    ports: &crate::ports::S3PortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(planned(context, &ports.chain, &request).await?.plan)
}
