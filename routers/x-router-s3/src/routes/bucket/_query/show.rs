use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{CallContext, Coin, DecimalString, Failure};
use x_ports::chain::identity::{hosting_account, organization_id};
use x_ports::chain::xs3::replicas;

use crate::bucket::{
    Bucket, ExpiryRule, Lease, Replica, Retention, bucket_named, coin_of, grace_ends_at,
    identity_of, read_only_since,
};
use crate::escrow::{self, ATOMS, ReplicaEscrow, Stored};
use crate::period::days_text;
use crate::ports::S3PortsRead;
use crate::price::MaxPrice;
use crate::swap::ACT;

/// The escrow of one replica's deployment, as the chain would settle it at its last block: what
/// the lease has drawn since the last settlement is taken off the funds, since the escrow settles
/// only when something touches it (x-spec X-48, the owner's decision E1).
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketShowEscrow)]
pub struct EscrowShown {
    /// The sequence of the deployment.
    pub dseq: DecimalString,
    /// `primary`, `backup-1`, …: the name of the deployment's group.
    pub place: String,
    /// The provider of the lease that draws it; `null` while the deployment has none.
    pub provider: Option<String>,
    /// The state the chain stored: `open` also for an escrow that holds nothing now.
    pub state: Stored,
    /// `funds - rate x (height - settled_at)`, whole `uact`, 0 when that is not above zero.
    pub balance: Coin,
    /// What the lease draws a block; `null` without a lease.
    pub price_per_block: Option<String>,
    /// How many blocks the balance lasts at that price, 0 when it is spent; `null` without a
    /// lease.
    pub runway_blocks: Option<DecimalString>,
    /// The same at 6 s a block (14 400 a day), rounded down to a tenth of a day; `0.0` when the
    /// balance is spent.
    pub runway_days: Option<String>,
}

impl EscrowShown {
    fn of(held: &ReplicaEscrow, height: u64) -> Result<Self, Failure> {
        let balance = held.balance_at(height)?.max(0) / ATOMS;
        let runway = held.runway_blocks(height)?;

        Ok(Self {
            dseq: DecimalString::from(held.dseq),
            place: held.place.clone(),
            provider: held.provider.clone(),
            state: held.state,
            balance: coin_of(Some(aura_chain_sdk::cosmos::base::v1beta1::Coin {
                denom: ACT.to_owned(),
                amount: balance.to_string(),
            }))?,
            price_per_block: held.price.map(|price| MaxPrice::from_atoms(price).text()),
            runway_blocks: runway
                .map(|blocks| DecimalString::from(u64::try_from(blocks).unwrap_or(u64::MAX))),
            runway_days: runway.map(days_text),
        })
    }
}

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
    /// The escrow of each replica's open deployment, in the order of their places, with its
    /// runway at the price of its lease.
    pub escrows: Vec<EscrowShown>,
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
    let hosting = hosting_account(organization_id(&identity));
    let height = ports.chain.status().await?.height;
    let escrows = escrow::read(&ports.chain, &hosting, chain_bucket.id)
        .await?
        .iter()
        .map(|held| EscrowShown::of(held, height))
        .collect::<Result<Vec<_>, Failure>>()?;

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
        escrows,
    })
}
