use futures::stream;
use korea_core::neutral::{OperationError, OperationRequest, PlanDigest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::CallContext;
use x_ports::files::FileChunks;

use crate::ports::FixturePorts;

/// The request of the command and of its plan, `_query/stamp.rs`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = FixtureStampRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The file to stamp.
    #[word]
    pub path: String,
    /// The digest of the plan the person consented to; the host fills it.
    pub plan_digest: Option<PlanDigest>,
}

#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FixtureStampResponse)]
pub struct Response {
    /// The file that was stamped.
    pub path: String,
}

/// The errors of the command and of its plan: none of its own.
#[derive(Debug, OperationError)]
pub enum Error {}

/// Writes `stamp` to the file. A command, so a stream is not its kind and `call_stream` refuses
/// it.
#[operation(summary = "Stamp a file", identity = "none", network = "none")]
pub async fn handler(
    _context: &CallContext,
    ports: &FixturePorts,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let chunks: FileChunks = Box::pin(stream::once(async { Ok(b"stamp\n".to_vec()) }));
    ports.files.write(&request.path, chunks).await?;

    Ok(Response { path: request.path })
}
