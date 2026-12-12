use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{CallContext, Failure};
use x_ports::chain::xs3::replicas;

use crate::bucket::{Bucket, Replica, bucket_named, identity_of};
use crate::ports::S3PortsRead;

/// `s3 bucket replicas <BUCKET>`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = S3BucketReplicasRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The bucket as `xs3://<target>`: its address `<name>.<organization>`, e.g. `xs3://docs.acme`
    /// (XS-5), or its ref (XS-68). The bare address or ref is refused (lead, C40).
    #[word]
    pub bucket: String,
}

/// The replicas of the bucket.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3BucketReplicasResponse)]
pub struct Response {
    /// The bucket as `ls` lists it.
    pub summary: Bucket,
    /// The replicas, in the order of the chain.
    pub replicas: Vec<Replica>,
}

#[derive(Debug, OperationError)]
pub enum Error {}

/// The replicas of a bucket and their states, as the chain holds them. Their backlog (XS-64) is
/// in the server's answer, which a later step reads through the tunnel.
#[operation(
    summary = "List the replicas of a bucket of XS3",
    identity = "none",
    presentation(list = "replicas")
)]
pub async fn handler(
    _context: &CallContext,
    ports: &S3PortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let record = bucket_named(&ports.chain, &request.bucket).await?;
    let leader = record.bucket.leader.clone();
    let replicas = replicas(&ports.chain, record.bucket.id)
        .await
        .map_err(Failure::from)?
        .into_iter()
        .map(|replica| Replica::of_chain(replica, leader.as_ref()))
        .collect::<Result<Vec<_>, Failure>>()?;

    let identity = identity_of(&ports.chain, record.bucket.identity_id).await?;

    Ok(Response {
        summary: Bucket::of_chain(&record, &identity)?,
        replicas,
    })
}
