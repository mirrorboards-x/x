use aura_chain_sdk::aura::identity::v1::QueryIdentitiesByControlKeyRequest;
use korea_core::neutral::{OperationError, OperationRequest, Refused, operation};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use x_core::{Address, CallContext, Failure};

use crate::identity::Identity;
use crate::ports::IdentityPortsRead;
use crate::queries::IDENTITIES_BY_CONTROL_KEY;

/// `identity list --control-key <ADDRESS>`.
#[derive(Debug, Deserialize, ToSchema, OperationRequest)]
#[schema(as = IdentityListRequest)]
#[serde(deny_unknown_fields)]
pub struct Request {
    /// The control key whose identities are listed, `aura1…`.
    pub control_key: String,
}

/// The identities of the control key.
#[derive(Debug, Serialize, ToSchema)]
#[schema(as = IdentityListResponse)]
pub struct Response {
    pub identities: Vec<Identity>,
}

#[derive(Debug, OperationError)]
pub enum Error {
    /// The control key is no account address of Aura.
    #[refusal(bad_request, code = "address_invalid", message = "{reason}")]
    AddressInvalid { reason: String },
}

/// The identities a key controls, every page of them, in the order of the chain.
#[operation(
    summary = "List the identities of a control key",
    identity = "none",
    presentation(list = "identities", name = "name")
)]
pub async fn handler(
    context: &CallContext,
    ports: &IdentityPortsRead,
    request: Request,
) -> Result<Response, Refused<Error>> {
    let control_key =
        Address::parse(&request.control_key).map_err(|reason| Error::AddressInvalid { reason })?;
    let found = ports
        .chain
        .query_every_page(
            context,
            IDENTITIES_BY_CONTROL_KEY,
            |pagination| QueryIdentitiesByControlKeyRequest {
                address: control_key.to_string(),
                pagination: Some(pagination),
            },
            |response| (response.identities, response.pagination),
        )
        .await
        .map_err(Failure::from)?;
    let identities = found
        .into_iter()
        .map(Identity::of_chain)
        .collect::<Result<Vec<_>, Failure>>()?;

    Ok(Response { identities })
}
