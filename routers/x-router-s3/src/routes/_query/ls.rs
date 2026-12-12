use std::collections::HashMap;

use aura_chain_sdk::aura::identity::v1::Identity;
use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{CallContext, Failure};
use x_ports::chain::identity::{identity_acting_as, organization_id};
use x_ports::chain::subject::organization_of;
use x_ports::chain::xs3::buckets_by_organization;

use crate::bucket::{Bucket, identity_of};
use crate::ports::S3PortsRead;

/// `s3 ls` takes no field: the buckets are those of the acting identity's organization.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = S3LsRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {}

/// The buckets of the organization.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3LsResponse)]
pub struct Response {
    /// The organization whose buckets are listed, e.g. `acme`: the top-level part of the name of
    /// the identity whose active key is the acting key.
    pub organization: String,
    /// The buckets in the order of their names, of every identity of the organization (XS-5); a
    /// destroyed one is a tombstone that holds only its name in the chain's history, and the
    /// chain's index of an organization's buckets leaves it out.
    pub buckets: Vec<Bucket>,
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
}

/// The buckets of the organization of the identity the acting key is the active key of, every
/// page of them, of any identity of the organization (`BucketsByOrganization`).
#[operation(
    summary = "List the buckets of the acting identity's organization",
    identity = "required",
    presentation(list = "buckets", name = "address")
)]
pub async fn handler(
    context: &CallContext,
    ports: &S3PortsRead,
    _request: Request,
) -> Result<Response, Refused<Error>> {
    let acting = context.required_acting_key()?.acting_address();
    let identity = identity_acting_as(&ports.chain, &acting)
        .await?
        .ok_or_else(|| Error::KeyWithoutIdentity {
            key: acting.to_string(),
        })?;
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
    })
}
