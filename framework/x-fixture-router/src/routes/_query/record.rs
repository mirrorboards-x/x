use futures::StreamExt;
use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{CallContext, Failure};
use x_ports::files::failures::FILE_NOT_FOUND;

use crate::ports::FixturePortsRead;

/// The plan shares the request and the errors of its stream.
pub use crate::routes::_stream::record::{Error, Request};

#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FixtureRecordPlan)]
pub struct Response {
    /// What recording does, in order; writing a file asks the person first.
    pub plan: PlanWithConsent,
}

/// The size of the file now, or `None` when there is none.
async fn size_of(ports: &FixturePortsRead, path: &str) -> Result<Option<usize>, Failure> {
    let mut chunks = match ports.files.read(path).await {
        Ok(chunks) => chunks,
        Err(failure) if failure.code == FILE_NOT_FOUND.code => return Ok(None),
        Err(failure) => return Err(failure),
    };

    let mut size = 0;
    while let Some(chunk) = chunks.next().await {
        size += chunk?.len();
    }

    Ok(Some(size))
}

/// Shows what `fixture stream record` would write, and writes nothing. It says what the file
/// holds now, so a plan seen before the file changed is another plan.
#[operation(
    summary = "Plan the recording of a file",
    identity = "none",
    network = "none"
)]
pub async fn handler(
    _context: &CallContext,
    ports: &FixturePortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let now = match size_of(ports, &request.path).await? {
        Some(size) => format!("`{}` holds {size} bytes now", request.path),
        None => format!("`{}` does not exist yet", request.path),
    };
    let steps = std::iter::once(now)
        .chain((1..=request.count).map(|number| format!("write `{}` with {number}", request.path)))
        .collect();

    Ok(Response {
        plan: PlanWithConsent::new(steps),
    })
}
