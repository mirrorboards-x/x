use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{CallContext, Failure};

use crate::grant::{Allowance, Grant, address_of};
use crate::ports::GrantPortsRead;

/// `grant list --granter <ADDRESS>` or `grant list --grantee <ADDRESS>`: exactly one side.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = GrantListRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The key whose grants and allowances to others are listed, `aura1…`.
    pub granter: Option<String>,
    /// The key whose grants and allowances from others are listed, `aura1…`.
    pub grantee: Option<String>,
}

/// The grants and allowances of one side, from the chain.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = GrantListResponse)]
pub struct Response {
    /// The `authz` grants, one for each type of message, in the order of the chain.
    pub grants: Vec<Grant>,
    /// The fee allowances, in the order of the chain.
    pub allowances: Vec<Allowance>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The request names neither side, or both.
    #[refusal(
        bad_request,
        code = "granter_or_grantee_required",
        message = "name exactly one of --granter and --grantee: the list is of one side"
    )]
    GranterOrGranteeRequired,

    /// The granter or the grantee is no account address of Aura.
    #[refusal(bad_request, code = "address_invalid", message = "{reason}")]
    AddressInvalid { reason: String },
}

/// The grants and fee allowances of a granter or of a grantee, every page of them: each grant's
/// type of message and expiration, "until revoked" when it has none, and each allowance's limit
/// left, expiration and types.
#[operation(
    summary = "List the grants of a granter or of a grantee",
    identity = "none",
    presentation(list = "grants")
)]
pub async fn handler(
    _context: &CallContext,
    ports: &GrantPortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let (grants, allowances) = match (&request.granter, &request.grantee) {
        (Some(granter), None) => {
            let granter = address_of(granter, "granter")
                .map_err(|reason| Error::AddressInvalid { reason })?;
            (
                ports.chain.grants_of_granter(&granter).await,
                ports.chain.allowances_of_granter(&granter).await,
            )
        }
        (None, Some(grantee)) => {
            let grantee = address_of(grantee, "grantee")
                .map_err(|reason| Error::AddressInvalid { reason })?;
            (
                ports.chain.grants_of_grantee(&grantee).await,
                ports.chain.allowances_of_grantee(&grantee).await,
            )
        }
        _ => return Err(Error::GranterOrGranteeRequired.into()),
    };

    Ok(Response {
        grants: grants
            .map_err(Failure::from)?
            .iter()
            .map(Grant::as_it_is)
            .collect(),
        allowances: allowances
            .map_err(Failure::from)?
            .iter()
            .map(Allowance::of)
            .collect(),
    })
}
