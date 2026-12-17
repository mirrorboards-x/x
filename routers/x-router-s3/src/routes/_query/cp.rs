use korea_core::neutral::{PlanWithoutConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::{CallContext, DecimalString};

use crate::download::resolve;
use crate::ports::S3PortsRead;

/// The plan shares the request and the errors of its stream.
pub use crate::routes::_stream::cp::{Error, Request};

/// What the download does, as the files port and the text of the two sides say.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = S3CpPlan)]
pub struct Response {
    /// What `cp` does, in order. It sends no transaction (XS-39), so it asks the person for
    /// nothing.
    pub plan: PlanWithoutConsent,
    /// The bucket as the URI names it: its address or its ref.
    pub bucket: String,
    /// The key of the object.
    pub key: String,
    /// The version `?v=` names; `null` for the current one.
    pub version: Option<DecimalString>,
    /// The path of the file.
    pub target: String,
    /// Whether a file at the target exists and is replaced.
    pub replaces: bool,
    /// The bytes of the part file the download goes on from, when the state beside it names the
    /// same bucket, key and version; otherwise `null`.
    pub resume_from: Option<DecimalString>,
    /// The bytes of a part file that cannot be resumed (no state, or one that names another
    /// bucket, key or version, or that does not read), which the download cuts; otherwise `null`.
    pub cuts: Option<DecimalString>,
}

/// Shows what `cp` of an object to a file does, and reads only the target, its part and the state
/// beside it: neither the chain nor the channel is asked. It refuses what the stream refuses
/// before it asks them.
#[operation(
    summary = "Plan the download of an object of a bucket to a file",
    identity = "required"
)]
pub async fn handler(
    _context: &CallContext,
    ports: &S3PortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let resolved = resolve(
        &ports.files,
        &request.source,
        &request.target,
        request.no_overwrite,
    )
    .await?;

    Ok(Response {
        plan: resolved.plan(),
        bucket: resolved.bucket.clone(),
        key: resolved.key.clone(),
        version: resolved.version.map(DecimalString::from),
        target: resolved.target.clone(),
        replaces: resolved.replaces,
        resume_from: resolved.resume_from().map(DecimalString::from),
        cuts: resolved.cuts().map(DecimalString::from),
    })
}
