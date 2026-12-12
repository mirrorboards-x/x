use korea_core::neutral::{PlanWithConsent, Refused, operation};
use serde::Serialize;
use utoipa::ToSchema;
use x_core::CallContext;

use crate::ports::FixturePortsRead;

/// The plan shares the request and the errors of its command.
pub use crate::routes::_command::stamp::{Error, Request};

#[derive(Debug, Serialize, ToSchema)]
#[schema(as = FixtureStampPlan)]
pub struct Response {
    /// What stamping does; writing a file asks the person first.
    pub plan: PlanWithConsent,
}

/// Shows what `fixture stamp` would write, and writes nothing.
#[operation(
    summary = "Plan the stamping of a file",
    identity = "none",
    network = "none"
)]
pub async fn handler(
    _context: &CallContext,
    _ports: &FixturePortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    Ok(Response {
        plan: PlanWithConsent::new(vec![format!("write `stamp` to `{}`", request.path)]),
    })
}
