use aura_chain_sdk::aura::identity::v1::QueryIdentityByNameRequest;
use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{CallContext, Failure};
use x_ports::chain::ChainError;
use x_ports::chain::failures::NODE_ANSWER_UNREADABLE;
use x_ports::chain::identity::{IDENTITY_BY_NAME, IDENTITY_NOT_FOUND, identity_acting_as};
use x_ports::chain::xs3::buckets_by_identity;

use crate::bucket::{Bucket, BucketState};
use crate::ports::S3PortsRead;

/// `s3 ls [--identity <NAME>]`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = S3LsRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The identity whose buckets are listed, e.g. `acme` or `acme/agent`. Without it, the
    /// identity whose active key is the acting key.
    pub identity: Option<String>,
}

/// The buckets of the identity.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3LsResponse)]
pub struct Response {
    /// The buckets in the order of their numbers; a destroyed one is a tombstone that holds only
    /// its name in the chain's history, and is not listed.
    pub buckets: Vec<Bucket>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// No identity has the name given.
    #[refusal(
        not_found,
        code = "identity_not_found",
        message = "no identity is named {identity}"
    )]
    IdentityNotFound { identity: String },

    /// The request names no identity and the call has no key whose identity it could be.
    #[refusal(
        bad_request,
        code = "identity_required",
        message = "name an identity with --identity, or act with --key as the active key of one: the buckets listed are of one identity"
    )]
    IdentityRequired,

    /// The acting key is the active key of no identity.
    #[refusal(
        not_found,
        code = "key_without_identity",
        message = "the acting key {key} is the active key of no identity: name one with --identity"
    )]
    KeyWithoutIdentity { key: String },
}

/// The buckets of an identity, every page of them, in the order of the chain.
#[operation(
    summary = "List the buckets of an identity",
    identity = "optional",
    presentation(list = "buckets", name = "address")
)]
pub async fn handler(
    context: &CallContext,
    ports: &S3PortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let identity = match request.identity {
        Some(name) => {
            let query = QueryIdentityByNameRequest { name: name.clone() };
            let found = match ports.chain.query(IDENTITY_BY_NAME, &query).await {
                Ok(found) => found,
                Err(ChainError::Refused(refusal))
                    if refusal.is_not_found()
                        || refusal.registered_in(&[IDENTITY_NOT_FOUND]).is_some() =>
                {
                    return Err(Error::IdentityNotFound { identity: name }.into());
                }
                Err(error) => return Err(Failure::from(error).into()),
            };
            found
                .identity
                .ok_or_else(|| NODE_ANSWER_UNREADABLE.failure("the chain answered no identity"))?
        }
        None => {
            let acting = context
                .acting_key()
                .ok_or(Error::IdentityRequired)?
                .acting_address();

            identity_acting_as(&ports.chain, &acting)
                .await?
                .ok_or_else(|| Error::KeyWithoutIdentity {
                    key: acting.to_string(),
                })?
        }
    };

    let mut buckets = Vec::new();
    for record in buckets_by_identity(&ports.chain, identity.id)
        .await
        .map_err(Failure::from)?
    {
        let bucket = Bucket::of_chain(&record, &identity)?;
        if bucket.state != BucketState::Destroyed {
            buckets.push(bucket);
        }
    }

    Ok(Response { buckets })
}
