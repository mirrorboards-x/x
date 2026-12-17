use std::collections::HashMap;

use aura_chain_sdk::aura::identity::v1::Identity;
use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{CallContext, Failure};
use x_ports::chain::identity::{identity_acting_as, organization_id};
use x_ports::chain::subject::organization_of;
use x_ports::chain::xs3::buckets_by_organization;

use crate::bucket::{Bucket, Custody, bucket_named, identity_of};
use crate::objects::{ObjectEntry, PAGE_KEYS, Session};
use crate::ports::S3PortsRead;
use crate::reference::listing_uri;
use crate::transport::Access;
use xs3_format::URI_SCHEME;

/// `s3 ls [<URI>]`: without a URI the buckets of the acting identity's organization, with
/// `xs3://<bucket>[/<prefix>]` the objects of one bucket.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = S3LsRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The bucket as `xs3://<target>`, its address `<name>.<organization>` (XS-5) or its ref
    /// (XS-68), and optionally a prefix of the keys, `xs3://<target>/<prefix>`, written as FORMAT.md
    /// §29.1 writes a key. Without it the buckets of the organization are listed.
    #[word]
    pub uri: Option<String>,
}

/// The buckets of the organization, or the objects of one bucket.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3LsResponse)]
pub struct Response {
    /// The organization whose buckets are listed, e.g. `acme`: the top-level part of the name of
    /// the identity whose active key is the acting key; for the objects of a bucket, the
    /// organization of the identity the bucket belongs to.
    pub organization: String,
    /// The buckets in the order of their names, of every identity of the organization (XS-5); a
    /// destroyed one is a tombstone that holds only its name in the chain's history, and the
    /// chain's index of an organization's buckets leaves it out. Empty when the request names a
    /// bucket.
    pub buckets: Vec<Bucket>,
    /// The objects of the named bucket under the prefix, every page of the server's listing in its
    /// order, the recovered copies and entries among them. Empty when the request names no bucket.
    pub objects: Vec<ObjectEntry>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The acting key is the active key of no identity.
    #[refusal(
        not_found,
        code = "key_without_identity",
        message = "the acting key {key} is the active key of no identity: act with --key as the active key of one, whose organization's buckets are listed"
    )]
    KeyWithoutIdentity { key: String },
    /// The bucket is of custody `platform`, whose key comes from the key service.
    #[refusal(
        conflict,
        code = "bucket_custody_platform",
        message = "the bucket {bucket} is of custody platform: its key comes from the key service, which a later step brings, so only the objects of a bucket of custody owner are listed"
    )]
    BucketCustodyPlatform { bucket: String },
}

/// The buckets of the organization of the identity the acting key is the active key of, every
/// page of them, of any identity of the organization (`BucketsByOrganization`); or, with a bucket's
/// URI, the objects of that bucket of custody `owner`, every page of the listing the server gives
/// through the call's channel, which in the shipped binary is `tunnel_not_available` until the mesh
/// tunnel is built.
#[operation(
    summary = "List the buckets of the acting identity's organization, or the objects of one bucket",
    identity = "required",
    presentation(list = "buckets", name = "address")
)]
pub async fn handler(
    context: &CallContext,
    ports: &S3PortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    // The text of the URI is judged before the chain is asked anything.
    let listing = request.uri.as_deref().map(listing_uri).transpose()?;
    let acting = context.required_acting_key()?.acting_address();
    let identity = identity_acting_as(&ports.chain, &acting)
        .await?
        .ok_or_else(|| Error::KeyWithoutIdentity {
            key: acting.to_string(),
        })?;
    if let Some(listing) = listing {
        let bucket = format!("{URI_SCHEME}{}", listing.bucket);
        let record = bucket_named(&ports.chain, &bucket).await?;
        // A bucket of custody `platform` gets its key from the key service (step 20); a listing
        // needs no key, but what the channel will need to open comes with that step too.
        if Custody::of_chain(record.bucket.custody)? != Custody::Owner {
            return Err(Error::BucketCustodyPlatform { bucket }.into());
        }
        // The identity is read first: a failure of the chain here must not throw away a finished
        // listing, which costs pages.
        let owner = identity_of(&ports.chain, record.bucket.identity_id).await?;
        let session = Session::open(ports, Access::Read, &record.bucket).await?;
        let objects = session.list(&listing.prefix, PAGE_KEYS).await?;

        return Ok(Response {
            organization: organization_of(&owner.name).to_owned(),
            buckets: Vec::new(),
            objects,
        });
    }

    // `BucketsByOrganization` leaves out the tombstones: its index holds no destroyed bucket
    // (aura-node-modules `xs3/keeper/query_server.go`), so none is filtered here.
    let organization_id = organization_id(&identity);

    let mut owners: HashMap<u64, Identity> = HashMap::new();
    let mut buckets = Vec::new();
    for record in buckets_by_organization(&ports.chain, organization_id)
        .await
        .map_err(Failure::from)?
    {
        let owner_id = record.bucket.identity_id;
        let owner = match owners.get(&owner_id).cloned() {
            Some(owner) => owner,
            None => {
                let owner = identity_of(&ports.chain, owner_id).await?;
                owners.insert(owner_id, owner.clone());
                owner
            }
        };
        buckets.push(Bucket::of_chain(&record, &owner)?);
    }

    Ok(Response {
        organization: organization_of(&identity.name).to_owned(),
        buckets,
        objects: Vec::new(),
    })
}
