//! The settings of a bucket that `bucket update` replaces (x-spec X-48, XS-39, XS-6, XS-36,
//! XS-75, XS-79, XS-81, XS-84), with the keeper's own validation, as `ValidateSettings` of the
//! SDK writes it (`ErrInvalidBucket`), and the rule of `x` for the expiry of the `runs/` prefix
//! (XJ-48, XS-79). `MsgUpdateBucket` replaces the whole set at once, so the command reads the
//! bucket first, changes the fields the request gives and sends the full set.

use aura_chain_sdk::aura::xs3::v1::{
    Bucket as ChainBucket, ExpiryRule as ChainExpiryRule, Retention as ChainRetention,
};

/// The most a prefix list holds (`MaxPrefixes`).
pub const MAX_PREFIXES: usize = 16;
/// The longest prefix in bytes (`MaxPrefixLength`).
pub const MAX_PREFIX_LENGTH: usize = 1024;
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
    /// The keeper's `ErrInvalidBucket`, in its own words.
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

    /// The rule of `x` first, then `ValidateSettings` of the SDK in its order.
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
        prefixes("append_only_prefixes", &self.append_only_prefixes)?;
        if self.expiry.len() > MAX_PREFIXES {
            return invalid(format!(
                "{} expiry rules, at most {MAX_PREFIXES}",
                self.expiry.len()
            ));
        }
        for (prefix, days) in &self.expiry {
            prefix_of("expiry prefix", prefix)?;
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

        prefixes("notification_prefixes", &self.notification_prefixes)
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

fn prefixes(field: &str, list: &[String]) -> Result<(), Invalid> {
    if list.len() > MAX_PREFIXES {
        return Err(Invalid::Settings(format!(
            "{} {field}, at most {MAX_PREFIXES}",
            list.len()
        )));
    }

    list.iter().try_for_each(|prefix| prefix_of(field, prefix))
}

fn prefix_of(field: &str, prefix: &str) -> Result<(), Invalid> {
    if !prefix.ends_with('/') || prefix.len() > MAX_PREFIX_LENGTH {
        return Err(Invalid::Settings(format!(
            "{field} {prefix:?} must end with / and have at most {MAX_PREFIX_LENGTH} bytes"
        )));
    }

    Ok(())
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
