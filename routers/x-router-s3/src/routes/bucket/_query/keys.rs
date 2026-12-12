use std::collections::BTreeSet;

use aura_chain_sdk::aura::xs3::v1::EpochKey;
use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{CallContext, DecimalString, Failure};
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::xs3::failures::BUCKET_MISSING;
use x_ports::chain::xs3::{bucket, epoch_keys, params, wrapped_keys};

use crate::bucket::{Bucket, Custody, bucket_named, identity_of};
use crate::ports::S3PortsRead;

/// `s3 bucket keys <BUCKET>`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = S3BucketKeysRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The bucket of custody `owner` as `xs3://<target>`: its address
    /// `<name>.<organization>` (XS-5) or its ref (XS-68). The bare form is refused (lead, C40).
    #[word]
    pub bucket: String,
}

/// The record the chain keeps of one epoch of the bucket's key (XS-54).
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3EpochRecord)]
pub struct EpochRecord {
    pub epoch: DecimalString,
    /// The key check of the epoch's key, 64 hex digits: what every key opened for the epoch must
    /// confirm before a client uses it.
    pub key_check: String,
    /// The epoch the `previous` of this record leads to; 0 when it has none (the first epoch).
    pub previous_epoch: DecimalString,
}

/// The wrapped keys of the bucket's current epoch.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3WrappedKeys)]
pub struct WrappedKeys {
    /// The epoch the keys are of; 0 before the bucket's first key.
    pub epoch: DecimalString,
    /// The tag of each wrapped key, 32 hex digits, in the order of the chain: the recipient of a
    /// key is known by its tag, and the chain does not say whose it is.
    pub tags: Vec<String>,
}

/// What the chain holds of the keys of an owner bucket.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketKeysResponse)]
pub struct Response {
    /// The bucket as `ls` lists it.
    pub summary: Bucket,
    /// The bucket's current epoch, as the bucket's record says it.
    pub epoch: DecimalString,
    /// The most recipients a bucket may wrap a key for (the module's `max_recipients`).
    pub max_recipients: u32,
    /// The records of the epochs, in the order of the epochs.
    pub records: Vec<EpochRecord>,
    pub wrapped_keys: WrappedKeys,
    /// The tags that more than one wrapped key of the current epoch carries (XS-31): a recipient
    /// wrapped twice, or two recipients with one key.
    pub repeated_tags: Vec<String>,
    /// Whether the wrapped keys are still of another epoch than the bucket's after the reads were
    /// made once more: a rotation fell between the first reads, and a second call shows the new
    /// state.
    pub epochs_disagree: bool,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The bucket's key is not an owner's: it has no wrapped keys to show.
    #[refusal(
        conflict,
        code = "bucket_custody_not_owner",
        message = "the bucket {bucket} is not of custody owner, so it has no wrapped keys: the key of a platform bucket comes from the key service"
    )]
    BucketCustodyNotOwner { bucket: String },
}

/// The key records and the tags of the wrapped keys of a bucket of custody `owner`, as the chain
/// holds them. Whose tag is whose, and whom the policy lacks, come from the policy of the bucket
/// and the vault's keys, which a later step reads (XS-31).
#[operation(
    summary = "Show the keys the chain holds of a bucket",
    identity = "none"
)]
pub async fn handler(
    _context: &CallContext,
    ports: &S3PortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let mut record = bucket_named(&ports.chain, &request.bucket).await?;
    if Custody::of_chain(record.bucket.custody)? != Custody::Owner {
        return Err(Error::BucketCustodyNotOwner {
            bucket: request.bucket,
        }
        .into());
    }
    let id = record.bucket.id;
    let mut records = epoch_keys(&ports.chain, id).await.map_err(Failure::from)?;
    let mut wrapped = wrapped_keys(&ports.chain, id)
        .await
        .map_err(Failure::from)?;
    if wrapped.epoch != record.bucket.epoch {
        // A rotation can fall between the reads (as in the opening of the keys): read the three
        // once more, and say they disagree only if they still do.
        record = bucket(&ports.chain, id)
            .await
            .map_err(Failure::from)?
            .ok_or_else(|| BUCKET_MISSING.failure(format!("the chain has no bucket {id}")))?;
        records = epoch_keys(&ports.chain, id).await.map_err(Failure::from)?;
        wrapped = wrapped_keys(&ports.chain, id)
            .await
            .map_err(Failure::from)?;
    }
    let max_recipients = params(&ports.chain)
        .await
        .map_err(Failure::from)?
        .max_recipients;
    let identity = identity_of(&ports.chain, record.bucket.identity_id).await?;

    let mut tags = Vec::new();
    for key in &wrapped.wrapped_keys {
        if key.tag.len() != TAG_LENGTH {
            return Err(NODE_ANSWER_UNREADABLE
                .failure(format!(
                    "a wrapped key of the bucket {id} has a tag of {} bytes, not {TAG_LENGTH}",
                    key.tag.len()
                ))
                .into());
        }
        tags.push(hex::encode(&key.tag));
    }
    let mut seen = BTreeSet::new();
    let mut repeated = BTreeSet::new();
    for tag in &tags {
        if !seen.insert(tag) {
            repeated.insert(tag.clone());
        }
    }

    Ok(Response {
        summary: Bucket::of_chain(&record, &identity)?,
        epoch: DecimalString::from(record.bucket.epoch),
        max_recipients,
        records: records
            .iter()
            .map(epoch_record)
            .collect::<Result<Vec<_>, Failure>>()?,
        epochs_disagree: wrapped.epoch != record.bucket.epoch,
        wrapped_keys: WrappedKeys {
            epoch: DecimalString::from(wrapped.epoch),
            tags,
        },
        repeated_tags: repeated.into_iter().collect(),
    })
}

/// The length of the tag of a wrapped key, in bytes (XS-28).
const TAG_LENGTH: usize = 16;

/// The length of a key check, in bytes (FORMAT.md §5).
const KEY_CHECK_LENGTH: usize = 32;

fn epoch_record(record: &EpochKey) -> Result<EpochRecord, Failure> {
    if record.key_check.len() != KEY_CHECK_LENGTH {
        return Err(NODE_ANSWER_UNREADABLE.failure(format!(
            "the key check of epoch {} has {} bytes, not {KEY_CHECK_LENGTH}",
            record.epoch,
            record.key_check.len()
        )));
    }

    Ok(EpochRecord {
        epoch: DecimalString::from(record.epoch),
        key_check: hex::encode(&record.key_check),
        previous_epoch: DecimalString::from(record.previous_epoch),
    })
}
