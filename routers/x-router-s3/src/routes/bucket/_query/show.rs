use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{CallContext, Coin, DecimalString, Failure};
use x_ports::chain::xs3::replicas;

use crate::bucket::{
    Bucket, ExpiryRule, Lease, Replica, Retention, bucket_named, coin_of, grace_ends_at,
    identity_of, read_only_since,
};
use crate::ports::S3PortsRead;

/// `s3 bucket show <BUCKET>`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = S3BucketShowRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The bucket as `xs3://<target>`: its address `<name>.<organization>`, e.g. `xs3://docs.acme`
    /// (XS-5), or its ref (XS-68). The bare address or ref is refused (lead, C40).
    #[word]
    pub bucket: String,
}

/// The bucket and what the chain holds of its state.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketShowResponse)]
pub struct Response {
    /// The bucket as `ls` lists it.
    pub summary: Bucket,
    /// The current epoch of the bucket's key: from 1 for `platform`, 0 for an `owner` bucket
    /// before its first key (XS-56).
    pub epoch: DecimalString,
    /// The term of the leader; 0 until the bucket had one.
    pub term: DecimalString,
    pub min_copies: u32,
    /// The lease of the primary replica, `null` when none is.
    pub primary: Option<Lease>,
    /// The lease of the leading replica, `null` when none is.
    pub leader: Option<Lease>,
    /// When the bucket lost its last leading replica and took reads only; `null` otherwise.
    pub read_only_since: Option<String>,
    /// When the last replica that left the bucket deletes its data: the end of the grace (XS-7,
    /// XS-10); `null` while any replica still learns or votes, and when none is retained.
    pub grace_ends_at: Option<String>,
    /// The deposit the organization's hosting account paid (XS-59).
    pub deposit: Coin,
    pub retention: Retention,
    /// The rules that expire objects under a prefix (XS-79).
    pub expiry: Vec<ExpiryRule>,
    pub append_only_prefixes: Vec<String>,
    pub notification_prefixes: Vec<String>,
    /// The replicas, in the order of the chain.
    pub replicas: Vec<Replica>,
}

#[derive(Debug, OperationError)]
pub enum Error {}

/// The state of a bucket as the chain holds it. The quota and the usage the replicas report
/// (XS-64) are in the server's answer, which a later step reads through the tunnel.
#[operation(summary = "Show a bucket of XS3", identity = "none")]
pub async fn handler(
    _context: &CallContext,
    ports: &S3PortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let record = bucket_named(&ports.chain, &request.bucket).await?;
    let chain_bucket = &record.bucket;
    let on_chain = replicas(&ports.chain, chain_bucket.id)
        .await
        .map_err(Failure::from)?;
    let identity = identity_of(&ports.chain, chain_bucket.identity_id).await?;

    Ok(Response {
        summary: Bucket::of_chain(&record, &identity)?,
        epoch: DecimalString::from(chain_bucket.epoch),
        term: DecimalString::from(chain_bucket.term),
        min_copies: chain_bucket.min_copies,
        primary: Lease::of_chain(chain_bucket.primary.as_ref()),
        leader: Lease::of_chain(chain_bucket.leader.as_ref()),
        read_only_since: read_only_since(chain_bucket)?.map(|time| time.to_string()),
        grace_ends_at: grace_ends_at(&on_chain)?.map(|time| time.to_string()),
        deposit: coin_of(chain_bucket.deposit.clone())?,
        retention: Retention::of_chain(chain_bucket),
        expiry: chain_bucket
            .expiry
            .iter()
            .map(ExpiryRule::of_chain)
            .collect(),
        append_only_prefixes: chain_bucket.append_only_prefixes.clone(),
        notification_prefixes: chain_bucket.notification_prefixes.clone(),
        replicas: on_chain
            .into_iter()
            .map(|replica| Replica::of_chain(replica, chain_bucket.leader.as_ref()))
            .collect::<Result<Vec<_>, Failure>>()?,
    })
}
