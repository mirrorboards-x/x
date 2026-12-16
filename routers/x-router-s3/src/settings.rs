//! The settings of a bucket that `bucket update` replaces (x-spec X-48, XS-39, XS-6, XS-36,
//! XS-75, XS-79, XS-81, XS-84), with the keeper's own validation, as `ValidateSettings` of the
//! SDK writes it (`ErrInvalidBucket`), and the rule of `x` for the expiry of the `runs/` prefix
//! (XJ-48, XS-79). `MsgUpdateBucket` replaces the whole set at once, so the command reads the
//! bucket first, changes the fields the request gives and sends the full set. The module has too what
//! `bucket update`, `bucket primary` and `bucket suspend` share of it: the settings as the answer
//! shows them ([`Shown`]), the `MsgUpdateBucket` that carries them, the test of a primary, and the
//! read of the settings after the transaction.

use aura_chain_sdk::aura::xs3::v1::{
    Bucket as ChainBucket, ExpiryRule as ChainExpiryRule, LeaseId, MsgUpdateBucket,
    Replica as ChainReplica, ReplicaMode as ChainReplicaMode, ReplicaState as ChainReplicaState,
    Retention as ChainRetention,
};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::Failure;
use x_ports::chain::ChainRead;
use x_ports::chain::xs3::bucket;
use xs3_format::{
    APPEND_ONLY_MOST, APPEND_ONLY_PREFIX_MOST, EXPIRY_MOST, EXPIRY_PREFIX_MOST, NOTIFICATION_MOST,
    NOTIFICATION_PREFIX_MOST, prefixes_within_bounds,
};

use crate::bucket::{ExpiryRule, Lease, Retention};
use crate::made::MadeFailure;

/// The largest `noncurrent_versions` (`MaxNoncurrentVersions`).
pub const MAX_NONCURRENT_VERSIONS: u32 = 10_000;
/// The largest `noncurrent_days` (`MaxNoncurrentDays`).
pub const MAX_NONCURRENT_DAYS: u32 = 3650;
/// The bounds of `days` of an expiry rule (`MinExpiryDays`, `MaxExpiryDays`).
pub const MIN_EXPIRY_DAYS: u32 = 1;
pub const MAX_EXPIRY_DAYS: u32 = 3650;
/// The prefix of the catalogues of the runs of XJobs (XJ-48) and the fewest days of a rule under
/// it: a run lasts up to 7 days (XS-79).
pub const RUNS_PREFIX: &str = "runs/";
pub const RUNS_LEAST_DAYS: u32 = 8;

/// Why a set of settings is refused before anything is signed.
#[derive(Debug, PartialEq, Eq)]
pub enum Invalid {
    /// The rule of `x` for every prefix under `runs/` (XS-79, XJ-48).
    ExpiryTooShort { prefix: String, days: u32 },
    /// The settings the chain's `ErrInvalidBucket` refuses, in the words of `x`: the field, the
    /// rule broken and the prefix or the bound it names.
    Settings(String),
}

/// The settings `MsgUpdateBucket` replaces, apart from the primary, which it replaces too and
/// which the command sends as the chain holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub noncurrent_versions: u32,
    pub noncurrent_days: u32,
    pub min_copies: u32,
    pub append_only_prefixes: Vec<String>,
    pub expiry: Vec<(String, u32)>,
    pub notification_prefixes: Vec<String>,
}

impl Settings {
    pub fn of_chain(bucket: &ChainBucket) -> Self {
        let retention = bucket.retention.unwrap_or_default();

        Self {
            noncurrent_versions: retention.noncurrent_versions,
            noncurrent_days: retention.noncurrent_days,
            min_copies: bucket.min_copies,
            append_only_prefixes: bucket.append_only_prefixes.clone(),
            expiry: bucket
                .expiry
                .iter()
                .map(|rule| (rule.prefix.clone(), rule.days))
                .collect(),
            notification_prefixes: bucket.notification_prefixes.clone(),
        }
    }

    /// `bucket` with these settings and nothing else changed.
    pub fn applied_to(&self, bucket: &ChainBucket) -> ChainBucket {
        ChainBucket {
            retention: Some(ChainRetention {
                noncurrent_versions: self.noncurrent_versions,
                noncurrent_days: self.noncurrent_days,
            }),
            min_copies: self.min_copies,
            append_only_prefixes: self.append_only_prefixes.clone(),
            expiry: self
                .expiry
                .iter()
                .map(|(prefix, days)| ChainExpiryRule {
                    prefix: prefix.clone(),
                    days: *days,
                })
                .collect(),
            notification_prefixes: self.notification_prefixes.clone(),
            ..bucket.clone()
        }
    }

    /// The rule of `x` first, then the checks of `ValidateSettings` of the SDK. `x` checks the
    /// prefixes of the expiry list before the days of any rule, so with several faults the message
    /// may differ from the keeper's, though the verdict is the same.
    pub fn validate(&self) -> Result<(), Invalid> {
        if let Some(too_short) = too_short(&self.expiry) {
            return Err(too_short);
        }
        let invalid = |reason: String| Err(Invalid::Settings(reason));
        if self.noncurrent_versions > MAX_NONCURRENT_VERSIONS {
            return invalid(format!(
                "noncurrent_versions {} is above {MAX_NONCURRENT_VERSIONS}",
                self.noncurrent_versions
            ));
        }
        if self.noncurrent_days > MAX_NONCURRENT_DAYS {
            return invalid(format!(
                "noncurrent_days {} is above {MAX_NONCURRENT_DAYS}",
                self.noncurrent_days
            ));
        }
        if !(1..=2).contains(&self.min_copies) {
            return invalid(format!("min_copies {} is not 1 or 2", self.min_copies));
        }
        prefixes(
            "append_only_prefixes",
            self.append_only_prefixes.iter().map(String::as_str),
            APPEND_ONLY_MOST,
            APPEND_ONLY_PREFIX_MOST,
        )?;
        prefixes(
            "expiry",
            self.expiry.iter().map(|(prefix, _)| prefix.as_str()),
            EXPIRY_MOST,
            EXPIRY_PREFIX_MOST,
        )?;
        for (prefix, days) in &self.expiry {
            if !(MIN_EXPIRY_DAYS..=MAX_EXPIRY_DAYS).contains(days) {
                return invalid(format!(
                    "expiry days {days} is outside [{MIN_EXPIRY_DAYS}, {MAX_EXPIRY_DAYS}]"
                ));
            }
            if let Some(append_only) = self
                .append_only_prefixes
                .iter()
                .find(|each| prefix.starts_with(each.as_str()) || each.starts_with(prefix.as_str()))
            {
                return invalid(format!(
                    "expiry prefix {prefix:?} overlaps the append-only prefix {append_only:?}"
                ));
            }
        }

        prefixes(
            "notification_prefixes",
            self.notification_prefixes.iter().map(String::as_str),
            NOTIFICATION_MOST,
            NOTIFICATION_PREFIX_MOST,
        )
    }
}

/// The rule of `x` (XS-79, XJ-48): a run of XJobs lasts up to 7 days, so no expiry rule whose prefix
/// starts with `runs/` (`runs/`, `runs/x/`, ...) has less than 8 days.
pub fn too_short(expiry: &[(String, u32)]) -> Option<Invalid> {
    expiry
        .iter()
        .find(|(prefix, days)| prefix.starts_with(RUNS_PREFIX) && *days < RUNS_LEAST_DAYS)
        .map(|(prefix, days)| Invalid::ExpiryTooShort {
            prefix: prefix.clone(),
            days: *days,
        })
}

/// The list of one field, decided by `xs3-format` with the field's own count and byte bound
/// (FORMAT.md section 30). The function answers yes or no, so a refusal names the field and the
/// first rule the list breaks, in the order of the format: the count, each prefix, the repeats.
fn prefixes<'a>(
    field: &str,
    list: impl Iterator<Item = &'a str> + Clone,
    most: usize,
    prefix_most: usize,
) -> Result<(), Invalid> {
    if prefixes_within_bounds(list.clone(), most, prefix_most) {
        return Ok(());
    }
    let refused = |rule: String| Err(Invalid::Settings(format!("{field}: {rule}")));
    let count = list.clone().count();
    if count > most {
        return refused(format!("{count} prefixes, at most {most}"));
    }
    let mut seen = std::collections::BTreeSet::new();
    for prefix in list {
        if !xs3_format::prefix_within_bounds(prefix, prefix_most) {
            return refused(format!(
                "the prefix {prefix:?} must have 1 to {prefix_most} bytes, end with /, have no . or .. segment and have no control character"
            ));
        }
        if !seen.insert(prefix) {
            return refused(format!("the prefix {prefix:?} is repeated"));
        }
    }

    refused("the list is not within the bounds of the format".to_owned())
}

/// An expiry rule as a person writes it, `<prefix>:<days>`, the days after the last colon.
pub fn parse_expiry(text: &str) -> Result<(String, u32), String> {
    let (prefix, days) = text.rsplit_once(':').ok_or_else(|| {
        format!("{text:?} is no expiry rule: write `<prefix>:<days>`, e.g. `runs/:8`")
    })?;
    let days = days.parse::<u32>().map_err(|_| {
        format!("the days of the expiry rule {text:?} are no whole number: write `<prefix>:<days>`")
    })?;

    Ok((prefix.to_owned(), days))
}

/// The settings of a bucket, as `MsgUpdateBucket` replaces them.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketSettings)]
pub struct Shown {
    pub retention: Retention,
    pub min_copies: u32,
    pub append_only_prefixes: Vec<String>,
    pub expiry: Vec<ExpiryRule>,
    pub notification_prefixes: Vec<String>,
    /// The lease of the primary replica, which the update sends as the chain holds it, since the
    /// message replaces it too; `null` when none is set.
    pub primary: Option<Lease>,
}

impl Shown {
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

/// The `MsgUpdateBucket` that replaces the settings of `held` by `after`, with `primary`.
pub(crate) fn update_message(
    signer: &str,
    held: &ChainBucket,
    after: &Settings,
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

/// The settings of the bucket as the chain holds them after the transaction, which is in a block:
/// whatever fails now is part of the answer, and then the settings are `fallback`, what `x` sent.
pub(crate) async fn read_back(
    reading: &ChainRead,
    bucket_id: u64,
    fallback: Shown,
    failure: &mut Option<MadeFailure>,
) -> Shown {
    match bucket(reading, bucket_id).await {
        Ok(Some(record)) => match Shown::of_chain(&record.bucket) {
            Ok(settings) => settings,
            Err(unreadable) => {
                failure.get_or_insert(MadeFailure::of_failure(unreadable));
                fallback
            }
        },
        Ok(None) => {
            failure.get_or_insert(MadeFailure::of_failure(
                x_ports::chain::failures::NODE_ANSWER_UNREADABLE
                    .failure("the chain has no bucket of the identifier it updated"),
            ));
            fallback
        }
        Err(error) => {
            failure.get_or_insert(MadeFailure::of_failure(error.into()));
            fallback
        }
    }
}
