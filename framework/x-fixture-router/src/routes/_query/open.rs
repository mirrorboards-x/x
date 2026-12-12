use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::CallContext;
use x_ports::data_keys::BucketId;

use crate::ports::FixturePortsRead;

/// `fixture open <BUCKET>`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = FixtureOpenRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The number of the bucket on the chain, an owner bucket with a key.
    #[word]
    pub bucket: u32,
}

/// The epochs whose keys the opening put in memory.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FixtureOpenResponse)]
pub struct Response {
    /// From the current epoch down, as the vault answered.
    pub epochs: Vec<u32>,
}

#[derive(Debug, OperationError)]
pub enum Error {}

/// Opens the keys of a bucket through the call's ports, with the key check the host installed,
/// and gives the epochs it put. A host without a key check refuses it with `port_unavailable`.
#[operation(summary = "Open the keys of a bucket", identity = "none")]
pub async fn handler(
    _context: &CallContext,
    ports: &FixturePortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let epochs = ports
        .data_keys
        .open_bucket_keys(BucketId::new(u64::from(request.bucket)))
        .await?;

    Ok(Response {
        epochs: epochs
            .into_iter()
            .map(|epoch| u32::try_from(epoch.get()).unwrap_or(u32::MAX))
            .collect(),
    })
}
